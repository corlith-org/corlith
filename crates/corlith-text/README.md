# corlith-text

Text formats and safe rendering of user-supplied text. Rendered output is placed into pages
without escaping, so this crate is the main defence against stored cross-site scripting.
See `docs/ARCHITECTURE.md`, "Text formats".

- `TextFormat`: configuration (machine name, label, version, ordered filters, markup
  policy, limits), serde with unknown keys refused. Built in: `plain`, `basic`, `rich`,
  `markdown`.
- `CompiledFormat::render` runs the filters, then always the sanitiser, and returns
  `SafeHtml`. `cache_key()` is `name:version:digest`; `summary()`, `SafeHtml::plain_text()`
  and `SafeHtml::toc()` read teasers, text and headings out of output.
- `Sanitiser`: allow-list sanitising on the WHATWG HTML parser, accepted only at a fixed
  point (output parses back to exactly itself).
- `SafeHtml`: constructible only by the sanitiser and `escape()` (no public constructor,
  no `From<String>`, no `Deserialize`; `compile_fail` doctests in `lib.rs` show it). Safe
  only as element content (eighth review Y4): no `Display`, no `AsRef<str>`, and it
  serializes as `{"safe_html": "…"}`, never as a bare string.
- `ImagePolicy` (eighth review Y13): images only from the site itself or the HTTPS hosts a
  policy lists; `loading="lazy"` and `referrerpolicy="no-referrer"` forced; `width`/`height`
  above `max_dimension` (default 2000) dropped.
- `TextFormat::widening(before)` / `Policy::widening` / `Limits::widening`: what a change
  lets authors do that they could not before (the application classes those changes as
  authority changes).

Status: **wired** into the application by the kernel's `text` module
(`crates/corlith-kernel/src/text.rs`) and the admin (`crates/corlith-admin/src/text_formats.rs`,
the content form, the public pages); awaiting independent verification. Its security
properties are written and tested, **not independently verified**, and the fuzz targets
have not been run for a meaningful time (ROADMAP, open items).

## What the application must do

Each point says how Corlith does it and which test shows it.

1. **Pages output only `SafeHtml` unescaped, and only as element content** (eighth review
   Y4). No template engine renders pages: the server sends `SafeHtml` as a typed page prop
   (`{"safe_html": …}`), and the frontend's one `FormattedText` component places it as the
   content of its own `div` — the only use of `dangerouslySetInnerHTML`, enforced by a lint
   rule and by `FormattedText.test.tsx`, which greps the sources. Because the type has no
   `Display` and serializes as an object, a template or `format!` cannot put it in an
   attribute, a `<title>` or a script by accident (`tests/output_contexts.rs`: a minijinja
   template given it in an attribute renders an escaped object; only reviewed files name the
   type). Text from `plain_text()`, `toc()` titles and format labels is plain text and is
   escaped.
2. **Render on output from the stored source, or cache by `cache_key()`.** Store what the
   author wrote plus the format's machine name, never only rendered HTML. To cache output,
   key it by `CompiledFormat::cache_key()` (it changes with the format's configuration,
   its filters' revisions and this crate's `RENDERER_REVISION`) and read it back with
   `CompiledFormat::restore()`, which sanitises it again. Cached text is data: never turn
   it into `SafeHtml` any other way (there is none). *Corlith:* the `formatted_text` field
   stores `{value, format}`; `TextService::render` caches under
   `<cache_key>:<sha256 of the text>` in the `text` bin and reads back through `restore()`;
   the public pages render after the page cache, from the source it holds
   (`kernel tests/text.rs` `rendered_text_is_cached_by_cache_key_and_read_back_only_through_restore`
   poisons the entry and finds it sanitised).
3. **Gate formats by permission.** Register `TextFormat::permission_name()`
   (`text.format.<name>.use`) for every format, check it when an author saves text in a
   format, and refuse a format the author may not use (a stored format someone else chose
   is rendered, but re-saving it requires the permission). `trusted_only` is a marker for
   the administration pages; this crate does not act on it. *Corlith:* checked on
   `entity.validate` for every write path (create, update, revert, values a hook handler
   altered, writes without an author). A value exactly as already stored (same text, same
   format) is kept without the permission, so editing another field of an item written in a
   format one may not use is possible; changing or restoring it is not
   (`saving_needs_the_formats_permission_on_create_update_and_revert`). `plain` and `basic`
   are granted to every signed-in user; any format keeping more than basic HTML has a
   restricted permission.
4. **Load formats from configuration with `TextFormat::compile`** (which validates) and
   register module filters in one `FilterRegistry`. A configured format that does not
   compile must stop the site from starting, not fall back to a looser format. *Corlith:*
   `TextService::start` (`a_stored_format_that_does_not_compile_stops_the_start`).
5. **Map errors.** `TextError` converts into `corlith_core::Error`: limit errors are
   validation errors for the author (shown on the form); others are configuration errors
   or internal. Never show the raw input back in the error. *Corlith:* keyed
   `fields.<name>` (`limits_are_the_authors_errors_and_never_quote_the_text`).
6. **Keep the content security policy.** This crate never emits scripts, styles, event
   handlers or `style` attributes; the site's CSP should still forbid inline script so a
   bug here is not exploitable on its own. *Corlith:* `script-src 'self'` with no
   `unsafe-inline`/`unsafe-hashes` on every page that shows formatted text (admin
   `tests/text_formats.rs` `every_page_that_shows_formatted_text_forbids_inline_script`);
   `img-src` adds only the hosts of `text.image_hosts`.
7. **Ids.** Heading anchors are `text-<slug>`; give the site's own ids a different
   prefix so they never collide. *Corlith:* the frontend uses no `text-` ids.

## Images (eighth review Y13)

By default an image is kept only when its URL is relative (the site itself); a
protocol-relative `//host/…` or `\\host/…` URL, `http://`, user information and every other
host are refused. A policy may list HTTPS hosts in `images.hosts`; the application allows
only hosts its operator listed in `text.image_hosts`, which are also the only additions to
the content security policy's `img-src`. Every image gets `loading="lazy"` and
`referrerpolicy="no-referrer"`, and a `width` or `height` above `images.max_dimension` is
dropped (the frontend also caps images at the column width). Same-site images still send
the viewer's cookies with a `GET` to a path of the author's choosing; the site's `GET`
routes change nothing, and the residual is recorded in the roadmap.

## Choices

**Sanitiser: own allow-list walk on `html5ever` 0.40 (MIT OR Apache-2.0), not `ammonia`.**
`ammonia` 4.2.6 (MIT OR Apache-2.0, maintained, current with the RustSec database as of
2026-12-13) was the obvious candidate, but it depends unconditionally on `cssparser`,
which is MPL-2.0: using it would need two new licence exceptions in `deny.toml`. Its
recent advisories (RUSTSEC-2025-0071, 2026-0193, 2026-0213, 2026-0373, 2026-0533) are all
in SVG/MathML handling and CSS filtering — features no format here allows. The parts that
are hard to get right (tokenising, tree construction, serialising and escaping) come from
`html5ever`, Servo's WHATWG parser, which has no RustSec advisory. This crate adds the
allow-list walk and a check `ammonia` does not have: output is accepted only when parsing
it again and cleaning that gives exactly the same bytes, and the re-parsed tree itself
serializes to the same bytes, so markup that mutates on re-parsing is refused
(`TextError::Unstable`) rather than returned. The policy can only select from a reviewed
universe of elements, attributes and schemes (`policy::ELEMENT_UNIVERSE`,
`GLOBAL_ATTRIBUTE_UNIVERSE`, `SCHEME_UNIVERSE`), so no configuration can allow script.

**Markdown: `pulldown-cmark` 0.13.6 (MIT).** Maintained, small, CommonMark-compliant;
0.13.6 includes the fixes for its two 2026 advisories (both in the wiki-link extension,
which is never enabled). `comrak` (BSD-2-Clause, allowed) is larger and was not needed.
Built with `default-features = false, features = ["html"]` (no command-line parser).

**Tests' oracle: `markup5ever_rcdom` 0.40.1 (dev only).** A second tree implementation, so
the tests check output with code the sanitiser does not share.

No new `deny.toml` entry is needed.

## Limits

`Limits` (defaults; ceilings): input 512 KiB (8 MiB), output and every filter's output
2 MiB (32 MiB), nesting depth 48 (256), elements 20 000 (500 000). Markup is fed to the
parser in 512-byte steps and parsing stops at the step after a budget is spent, so the
known parser amplifications (re-created formatting elements, scope checks over a deep
stack of open elements) end early. `tests/limits.rs` renders hostile inputs of the full
input size through every format under a time bound.

## Tests

- `tests/xss_corpus.rs`: 150 vectors in 11 families (script tags, event handlers, script
  URLs with entity, whitespace, control-character and case obfuscation, `srcset`,
  SVG/MathML namespace confusion, `noscript`/`template`/`style`/`textarea`/`title`/`xmp`
  parsing contexts, mutation patterns, embeds and forms including `formaction`, `<base>`,
  meta refresh, CSS, DOM clobbering, links) through every format and every policy; each
  output is checked on the tree an independent parser builds.
- `tests/markdown.rs`: 42 Markdown bypasses (raw HTML, inline/reference/autolinks with bad
  schemes, image titles).
- `tests/properties.rs`: generated markup and text — safety, stability, idempotence,
  extraction, limits.
- `tests/limits.rs`: hostile inputs at full size, typed errors.
- `fuzz/`: cargo-fuzz targets `render` and `sanitise` (Linux/macOS only; see
  `fuzz/README.md`).
