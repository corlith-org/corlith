# Fifty-first review — the attribute scanner of `corlith-text`

**This is an agent review. It does not replace the required human review of this security-critical change.**

Tree reviewed: `foundation` at `13a897b`, diff `40015bb..foundation` for `crates/corlith-text` and `crates/corlith-i18n`. Windows only. Nothing was fixed, committed, pushed or merged.

## Verdict: no go

The scanner itself held up: I could not make it undercount, change the tree, or panic. But the new charge for formatting tags is itself quadratic (AR1). An accepted 512 KB input now costs 5.6 s in one optimised parse at the default limits, where the same input costs about 40 ms with the charge switched off. That is worse than AQ1, which this change set out to close.

Conditions for a go:
1. AR1 fixed, with its input added to `hostile()`.
2. AR2 fixed or accepted by Aaron.
3. AR3 decided by Aaron: whether refusing that legacy markup is acceptable.

"Demonstrated" means I ran it; "read" means I followed the source. Timings are from an optimised build unless marked "test profile".

## Findings

### AR1 (High; demonstrated). The formatting charge walks the whole list of active formatting elements at every formatting tag, and that list is not bounded by depth.

- **Where:** `crates/corlith-text/src/dom.rs:856-887` (`charge_formatting`, `self.builder.trace_handles(&held)` at `:881`) and `:897-908`.
- **Cause:** `trace_handles` visits every open element and every entry of the active formatting list (html5ever 0.40.1 `tree_builder/mod.rs:269-292`). The library itself only ever looks back to the last marker. Entries can be left behind markers for good: in `<td><b><object></td>`, the `</td>` clears only back to the `object` marker, so the `b` entry stays behind the cell's marker.
- **Not charged:** with no attributes the charge is 0, so the budget never stops it.
- **Scenario:** `<table><tr>` + `<td><b><object></td>` × N, then `</b>` repeated. Each `</b>` is 4 bytes and walks all N entries.

| Input (default limits, all accepted) | One parse |
|---|---|
| 6,600 cells + 93,000 `</b>` (504 KB) | 2.4 s |
| Same with `</x>` instead of `</b>` (control) | 94 ms |
| 3,300 cells + 93,000 `</b>` | 1.0 s |
| 6,600 cells + 46,500 `</b>` | 1.3 s |
| Denser: 480 cells of 36 formatting tags each, then `</b>` to 512 KB | 5.6 s |
| Denser, control with `</x>` | 0.53 s |

- **Attribution:** with `charge_formatting` made to return early, the 504 KB input took 37 ms.
- **Through the formats (504 KB, default limits):** `rich` 1.7 s and `basic` 1.7 s, against 0.1 s for the control. In the test profile: 20.5 s and 26.6 s, over the 20 s bound of `hostile_input_ends_quickly_in_every_format`, which has no such input. `markdown` is unaffected.
- **At `Limits::CEILING`:** 40,000 cells + 200,000 `</b>` (1.6 MB) took 87 s; 20,000 cells + 100,000 took 13.4 s (58 ms with the charge off). A full 8 MB input extrapolates to tens of minutes.
- **`extract::urls_in`** (`src/extract.rs:201`) parses unsanitised markup with the ceiling limits, so a 512 KB stored text can hold several times more entries there (read, not timed).
- **Fix:** pay for the walk itself, for example spend one unit per handle traced, so the budget bounds it. Better, keep a count of attributes held by formatting entries in the sink rather than walking on every tag. Add both inputs above to `hostile()`.

### AR2 (Medium; demonstrated; predates the change). Text and comments make tree nodes without any budget: 512 KB of input holds about 84 MB.

- **Where:** `dom.rs:699-704` (`node_for`), `:810-815` (`append_before_sibling`), `:750-762` (comments and processing instructions). `size_of::<Node>()` is 160 bytes.
- **Scenario 1:** `<table>` + `\n` × 524,280 + `x`. Each newline is its own token, and each foster-parented token makes a text node that is merged into its neighbour but stays in the arena. Result: 524,285 nodes, about 84 MB plus one small string each, accepted, parse 124 ms; `rich` 280 ms. `\r` does the same.
- **Scenario 2:** `<!>` or `<?>` repeated: 174,765 nodes (28 MB) from 512 KB.
- **At the ceiling:** 1 MB gave 1,048,573 nodes (167 MB), so 8 MB is about 1.3 GB for one render (extrapolated; I kept the probe small).
- This is four times the 25 MB that AQ4 reported for attributes, and the new attribute budgets do not touch it. The claim under review is about attributes only, so this does not contradict it.
- **Fix:** append foster-parented text to the previous sibling's text without creating a node, and count every node (text, comment, instruction) against a budget.

### AR3 (Low; demonstrated). Legacy markup with an unclosed formatting tag in each paragraph is refused, with a message about quotation marks.

- **Where:** `dom.rs:38-41` (`COMPARISONS_PER_BYTE`, `COPY_AND_SORT`), `:876-886`.
- **Scenario:** `<p><font face="Arial" size="2" color="red" style="x">text` × 2,336 paragraphs (146 KB, about 11,700 elements, under every other limit). `rich` answers `TooManyAttributes`; `basic` accepts.
- **Why:** the first parse charges about 1,540 per paragraph and passes. Its serialisation has four nested `font` per paragraph, and re-parsing that in the sanitiser charges about 7,180 per paragraph, which spends the 16.7 M budget. So the refusal comes from the crate's own output.
- **Contributing factors:**
  - Each element is counted twice (once on the stack, once in the list).
  - The budget is fixed by `max_input_bytes` even when the sanitiser parses up to `max_output_bytes`.
  - The whole budget is worth about 10–20 ms of CPU, while other limits allow 50–180 ms parses.
- The message blames a missing quotation mark when none is missing.
- **Accepted at the limits (not refused):** a word-processor paste with a conditional-comment header, an office export with three nested fonts, three unclosed wrapper fonts with 5,700 inner fonts, a spreadsheet table with 6–7 attributes per cell, a table with 8 attributes per cell, inline SVG with 10 attributes per path, misnested `b`/`i`, unclosed anchors, and table cells with unclosed fonts. The only other refusals were `TooManyElements`, in `basic`.
- **Fix:** count each element once; give formatting its own, larger budget, or scale it to the bytes actually parsed; and use a different message when the formatting charge is what ran out.

### AR4 (Low; demonstrated; predates the change). At the ceiling, depth times tokens costs 5–10 s per render.

- **Where:** scope checks in the library through `dom.rs:722-724` (`elem_name`), and `:294-303` (`is_inclusive_ancestor`).
- **Measured on 1 MB (one eighth of the ceiling input), depth 256:**
  - one parse: `</li>` after 254 `div` 0.50 s; `</x>` after 254 `span` 0.68 s; newlines in a deep table 0.93 s;
  - through `rich`: `<li>` after deep `div` 4.7 s; `<dd>` after deep `span` 5.3 s.
- It scales with depth × size (74 ms at the defaults), so it is linear, but the README's "end early" does not hold at the ceiling. A full 8 MB input is roughly 5–10 s where the element limit does not stop it sooner (extrapolated).
- **Fix:** a budget of stack steps, or a lower depth ceiling.

### AR5 (Info). Smaller points.

- **No linearity test of the parser (read).** `assert_linear` is used only for the serializer and `auto_link`. The scanner and budgets are covered by the 20 s bound alone, which AR1 passes in an optimised build.
- **Missing-quote tolerance dropped (read).** A tag swallowing prose was refused after 16,384 words before; now after about 5,800. Refusing beats silently eating the text, but it is a change.
- **Byte order mark (read).** The library with default options drops one at every `feed`, so also after a `</script>` pause; the new code keeps those. This matches the stated claim. `clean_url` refuses `U+FEFF` before a scheme, so no URL check weakens.
- **Timing tests (demonstrated).** Six runs of the unit tests and one of `tests/limits.rs` (252 s) passed while other builds were running. `growth.rs` is sound for exponents above about 1.5 and cannot see a quadratic with a small constant.

## Checked and found sound

- **The scanner keeps step with the tokenizer (demonstrated).** 1,380,000 generated fragments in the test profile, so the `debug_assert` at `dom.rs:918` was live. Each was parsed in pieces and by the library in one piece with the same options, and the serialised trees compared. No undercount, no tree difference, no panic.
  - Covered: raw text, RCDATA, script escaped and double-escaped; `plaintext`; character references split across pieces in text and in values; NUL, CR, CR LF, form feed; byte order marks; CDATA in and out of foreign content; bogus comments and doctypes; `noscript`; `template`; `select`, foreign content and table contexts around raw-text elements; `meta charset`; multi-byte characters; runs of 480–540 bytes to move piece boundaries.
  - Three deliberate breaks of `scan.rs` (silent verdict, form feed, raw flag for `Open`) were each caught within 30,000 cases; a fourth, which only overcounts, was not, as expected.
- **State machine against the source (read).** `At::after` matches the library's tag states.
  - Character references use peek and discard and push back what they do not use, so the byte stream is what the tokenizer sees.
  - A `>` always resolves a pending reference or look-ahead, so no token arrives later than the piece that ends it.
  - The verdict character after `</name` in raw text either emits text at once or is silent inside a tag, in every raw state.
- **The duplicate check is an atom comparison (read; timed).** Long names with shared prefixes cost nothing extra: 5,000 names of 305 bytes parsed in 9 ms.
- **The charge is never too low for what it covers (read).** Tree attributes equal the entry's tag attributes, and every other clone in the tree builder creates an element that the count and byte budgets see.
- **Attribute budgets (read).** Count and bytes are spent at every `create_element`, checked after each piece and after `end()`. No partial tree escapes.
- **`trace_handles` is used safely (read).** No conflicting borrow; public API. Its cost is AR1.
- **No panic site in the library reachable (read, and the fuzz).** `end()`'s assertions cannot fire.
- **No superlinear cost found elsewhere at the default limits (demonstrated).** About 45 hostile shapes at 512 KB parsed in at most 180 ms, apart from AR1.
- **No sanitiser guarantee weakens (read).** Stages and escaping are unchanged, and errors propagate.

## Not checked

- Linux, clippy, `cargo fmt`, any other crate.
- Reverting the author's guards to see their tests fail (rule 11), beyond the mutations above.
- A full 8 MB run at the ceiling; ceiling figures are extrapolated from 1–1.6 MB.
- The filters and extractors beyond the timings above; the markdown library's own worst cases.
- Non-SIMD targets, where the tokenizer splits text differently (AR2 could differ).
- The stale depth estimate during adoption, beyond reasoning that it does not underestimate.
- The differences from a browser that the sink has always had (`annotation-xml` integration points, template contents as children).

All throwaway files are removed, `git status` is clean at `13a897b`, and `target/agents/review51` is deleted. Drive C has 213 GB free.

## Status of the findings (added by the author of the fixes)

"Fixed" means written and tested by the author, awaiting independent verification. All of it is
in `corlith-text`; the table of costs and what pays for each is in `src/steps.rs`. Timings are of
one optimised parse (`urls_in`) on Windows unless marked.

| Finding | Status |
|---|---|
| AR1 | Confirmed, fixed: one budget of steps, 128 for each byte parsed, pays for everything that is not constant time: comparisons in a tag, every stop of a walk over the open or the active formatting elements, copied and sorted attributes, and the crate's own walk at a formatting tag. The two inputs are refused after 18 and 36 ms at the default limits (2.2 and 5.7 s before), and after 0.4 and 0.8 s with 8 MB at the ceiling. Two more costs were found and are paid from it: markers left behind in the list, which the library passes without a call (0.7 s for 512 KB and growing with the square), and a stack thousands deep that the estimate of the depth did not see (9.8 s for 512 KB). Tests: `src/dom.rs` `walks_over_formatting_elements_left_behind_are_paid`, `every_walk_over_open_elements_is_paid`, `a_stack_deeper_than_estimated_is_refused_early`; `tests/limits.rs` `formatting_left_behind_is_refused_early` |
| AR2 | Confirmed, fixed: text put before a table joins the text there without a node, and nodes of every kind have a limit, four for each element allowed (`TooManyNodes`). The newlines take 19 MB in `rich` (139 before), of which the tree is a small part. Tests: `every_node_is_counted`, `text_put_before_a_table_joins_the_text_there`, `comments_and_texts_count_as_nodes` |
| AR3 | Confirmed, fixed: that document and nine others like it are accepted; each element counts once, the budget follows the bytes really parsed, and what is refused for its structure says so (`TooComplex`), not that a quotation mark is missing. Tests: `legacy_and_pasted_markup_is_accepted`, `ordinary_markup_takes_a_small_part_of_its_steps` |
| AR4 | Confirmed, fixed: depth times tokens is paid from the same steps. A full 8 MB input at the ceiling is refused after at most 1.5 s; the slowest accepted one found takes 1.9 s in `rich` for 2 MB, about 4 s at the limit of elements (extrapolated). `auto_link` no longer climbs from every text to the root |
| AR5 | Fixed: `reading_hostile_markup_is_linear` measures the whole parser on 28 shapes at two sizes, and the inputs above are in `hostile()`. The smaller tolerance for a missing quotation mark stays as it is |

**Correction (after the fifty-third review, AT2).** The times in the row AR4 were too low. A step
costs 0.2 to 2.3 ns, not about one, and comparing formatting tags was charged too little. That
review measured refusals of up to 0.50 s for 2 MB (about 2 s for 8 MB, extrapolated) and accepted
renderings of 0.8 to 1.4 s for 2 MB. With the charge corrected, a refused parse of 8 MB takes 1 to
2.4 s in the slowest shapes measured. The rows above are left as they were written.

Also found: the text of headings nested in headings was read, and copied into the titles of
`SafeHtml::toc`, once for each heading around it (up to 128 times at the ceiling). Both now have
steps of their own.

**This is an agent review; human review of the security-critical change it covers remains outstanding.**
