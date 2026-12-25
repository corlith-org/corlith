# The Page Designer

*The design this was built from. Where the two differ, the code is right.* Everything is part of Corlith's core: there is no package `page_designer`. Numbers called
*targets* have not been measured.

## 1. Summary of decisions

| # | Decision | Section |
|---|---|---|
| D1 | A designed page is an ordinary composition with an optional, versioned `design` beside its parts. There is no second document model. | 3 |
| D2 | The document model, style compiler, drawing of parts, editor and serving are **core**, and so are the starters, the content type for designed pages and the use counter. | 2 |
| D3 | Styles are typed values. Text typed by a person never becomes CSS. One property table drives a Rust compiler (what visitors get) and a small TypeScript one (what the canvas shows), held to the same output byte for byte. | 4 |
| D4 | Compiled styles are same-origin files with content-based names. They never contain `url()`. Nothing is inline. The site's content security policy is unchanged. | 4, 9 |
| D5 | The canvas is an empty frame the editor itself fills through React. No page is loaded in it, so `frame-ancestors 'none'` stays. | 6 |
| D6 | Every drag is a front for the same move command a key or dialog gives. | 7 |
| D7 | Other packages add parts through `[[pieces]]`: they send `UiDocument`s, and the page's design reaches named areas of them. | 8 |
| D8 | Many of the equivalents' widgets are *starters*: prepared groups of a few basic parts, not code of their own. | 5 |

New words: a **starter** is a prepared tree of parts that is copied into a page. An **area** is a named place of a part that can be styled (a
tab's title). A **shared style** is a named look used by many parts. **Site styles** are the site's own colours, type styles, sizes, devices and shared styles.

## 2. Why it is core

ARCHITECTURE.md ("Rich interfaces") plans a designer that ships its own frontend bundle in a sandboxed frame on a separate origin. This design does not follow that plan, for
these reasons.

| Question | Bundle in a separate frame | Core editor (chosen) |
|---|---|---|
| "Plugins never send HTML or scripts" | An exception for one package, and a precedent | Holds without exception |
| Content security policy | Needs `frame-src`, a second origin and certificate for every self-hosted site | Unchanged |
| True picture while editing | The frame cannot use the site's React components, so it draws a second version of every part | The canvas draws with the public page's own components |
| Without the package | Pages need it to be drawn, or lose their look | There is none to remove |
| Speed | A guest call per part or page | None: drawing is core code |
| Cost | Core stays small | Core grows by an editor and about thirty kinds of part |

The last row is the real price. It is limited in three ways: the editor is a separate chunk that public pages never load; new parts reuse the nodes interface 0.3 adds
anyway (`slides`, `gallery`, `map`, `video`, `accordion`, `tabs`, `compare`…), so there is one component per job; and only fields whose setting "Pages can be designed" is on use it.

**No package.** An earlier version of this design kept the starters, kits, a content type `landing_page` and a capability `design:offer`, which switched the designer on, in a package
`page_designer`. None of that is needed: an administrator switches the designer on for each field, and a new site has the content type `designed_page` ("Designed page") for it. A site from
before that is offered the type under Structure.

The isolated-frame item in ROADMAP.md may still be wanted for other packages. The designer does not depend on it.

| What | Where |
|---|---|
| Model, checks, conversion, versioning | `corlith-composition` |
| Style types and compiler | `corlith-design` |
| Serving, site styles, access, what is kept for others, use counter | `corlith_kernel::design` |
| Content type `designed_page` | `corlith_kernel::system` |
| Public components and motion script | `frontend/src/components/parts` |
| Editor, ready-made sections and pages | `frontend/src/design` |

## 3. The document

### 3.1 Shape

```json
{
  "parts": [
    { "kind": "box", "id": "hero", "parts": [
      { "kind": "heading", "id": "h1", "level": 2, "text": [{ "text": "Fresh bread, daily" }] },
      { "kind": "button", "id": "b1", "text": "See the shop", "link": { "path": "/shop" } }
    ] }
  ],
  "design": {
    "version": 1,
    "page": { "frame": "full_width", "hide_title": true },
    "parts": {
      "hero": {
        "name": "Opening",
        "element": "section",
        "styles": { "self": { "base": {
          "layout": "column", "gap": { "size": "l" }, "padding": [{ "size": "xl" }],
          "background": [{ "colour": { "token": "surface" } }] },
          "at": { "phone": { "padding": [{ "size": "m" }] } } } }
      },
      "b1": { "shared": ["main_button"], "styles": { "self": { "hover": { "shadow": [{ "size": "m" }] } } } }
    }
  }
}
```

- `design` is optional and left out when absent, so every stored composition keeps its exact bytes and meaning.
- **Content stays in `parts`; looks go in `design`.** Words, pictures, links and structure are content. Search, translation, the web API and the ordinary editor read `parts` alone.
- `design.parts` is keyed by part id. An entry may hold: `name` (structure list), `anchor`, `element`, `label` (for screen readers), `hide_on`, `motion`,
  `conditions`, `shared` and `styles`.
- `styles` is area → `base`, `at.<device>`, `hover`, `focus`, `active`, `selected`; each state may have its own `at`.
- Every object refuses unknown keys, as compositions do now. An entry without a part is refused on save. What is not set is left out: `null` is refused anywhere in a design by the model, and by both
  compilers in what they read, and `off` is `true` or absent.
- `page.styles` is the look of the page itself. It has one area, listed in the table beside the kinds of part as `page.self`.
- Ids are 1 to 32 of `a-z`, `0-9`, `_` and `-`. Those of parts and those of items (tabs, panels, slides, sides, pictures) are one namespace, unique in the whole composition. `__proto__` and `constructor` are
  valid ids: ordinary compositions may have them, and becoming designed changes no part (section 3.4). So code in the browser keeps what it stores by id in a `Map` or an object without a prototype, never in `{}`.
- Numbers are whole. Lengths, ratios and values shown are thousandths, percentages thousandths of a per cent, angles thousandths of a degree, places on a map millionths of a degree, times milliseconds
  (`plays_every` too) and points in a video seconds.
- Backgrounds with pictures name a media file. `Composition::files()` includes them, so usage, private files and the writer rule cover them.

### 3.2 New kinds of part

| Group | Kinds | Drawn with |
|---|---|---|
| Layout | `box`, `spacer` | new |
| Basic | `button`, `icon`, `icon_list`, `video`, `audio`, `shape_text`, `notice` | 0.3 nodes where they exist |
| With parts inside | `tabs`, `accordion`, `slides`, `flip`, `side_panel`, `hint` | 0.3 nodes, extended to hold parts |
| Values | `counter`, `progress`, `rating`, `countdown`, `chart` | 0.3 nodes |
| Media | `gallery`, `compare`, `map` | 0.3 nodes |
| Live | `listing`, `menu`, `terms`, `search`, `trail`, `site` (logo, name, slogan), `item` (fields of the current item), `piece` | core data already shown elsewhere |
| Words that change | `changing_text` | new |

The twelve existing kinds stay as they are. `heading` gains an optional link and levels 1 and "none"; `image` gains link and large view; `check_link` gains
`tel:` and `#anchor`; runs gain `underline`, `strike`, `raised`, `lowered` and a `colour`, the name of one of the seven theme colours, each only where the text format allows it. (No free colour in a run: a
name is a fixed class of the core's stylesheet, so words never need a sheet of their own.) A text format has no element for a colour, so **a format allows coloured words exactly when it keeps `span`**, the element that means nothing
but its look: of the formats Corlith brings, `rich` does, `basic` and `plain` do not. The marks follow the elements in the same way (`u`; `s` or `del`; `sup`; `sub`), telephone links need links and the `tel` scheme,
anchor links need links and relative addresses (`composition::designed_rules`). New optional
keys are left out when unset, so old values do not change.

These kinds are refused unless the field's settings allow a design. Fields that do not are exactly as strict as today.

### 3.3 Limits

| Limit | Now | Designed fields |
|---|---|---|
| Parts | 1,000 | 1,000 |
| Depth | 4 | 8 |
| Bytes | 512 KiB | 768 KiB, design included (a working copy holds 1 MiB) |
| JSON nesting | 48 | 48 (eight levels of the deepest container need fewer than 40) |
| Declarations | none | 20,000 a page, 200 a part (and for the page itself) |
| Compiled sheet | none | 256 KiB before compression |
| Devices beside the wide one | none | 7 |
| Slides, tabs, panels, pictures, places, rows, changing words | none | 50 a part |
| Areas styled | none | 20 a part |
| Shared styles | none | 10 a part |
| Settings of a piece | none | 64 KiB |
| An effect's time and its delay | none | 10 s each; 2 s between the parts inside |
| How long a slide stays | none | 2 to 60 s |
| Zoom of a map | none | 1 to 20 |

The last column is `limits` in `crates/corlith-design/properties.json`, which the model, the server's compiler and the editor read. Bytes and JSON nesting are the
model's (`MAX_DESIGNED_BYTES`, `MAX_JSON_DEPTH`). Two numbers are also elsewhere, held equal by tests: parts and depth in the model, for every composition, and the sheet's size in the check of `corlith-theme`. Bounds of single values (the length of a title, the marks of a rating) are in the model, beside their checks.

### 3.4 Conversion, both ways

| From → to | What happens | Loss |
|---|---|---|
| Ordinary → designed | `design: { "version": 1 }` is added. Parts are untouched. `columns` and `group` stay valid and can be styled | None |
| Designed → ordinary, **show without design** | `design.off: true`. The page is drawn plainly and edited in the ordinary editor. Turning it on again gives back the same design | None |
| Designed → ordinary, **simplify** | The design is removed and each new kind becomes its declared plain form: a box its contents, tabs and accordion a heading and the parts of each panel, a button a paragraph with a link, a countdown its date | Listed part by part before the person confirms; the revision before stays |

While the design is off or a person uses the ordinary editor, kinds it does not know are shown as fixed cards that can be moved or removed, and text in known
kinds can be edited. Ids do not change, so the design still fits. Deleting a part deletes its entry. A part added there has no entry and uses the theme's look.

Test of losslessness: for any valid document, `on(off(d)) == d`, and `remove_design(add_design(c)) == c` byte for byte (property tests).

### 3.5 Translations

A translation holds its own words. Its `design` is either `{ "version": 1, "follow": true }` or its own.

- **Follow** (default): shown with the original's design, matched by part id. A new translation copies the parts, so ids match. Parts only in one language are listed in the
  problems panel.
- **Own**: the design is copied and changes separately; "Return to the original's design" goes back.
- The original's design is read only through `translation::completed`, so a visitor who may not see the original's field gets neither.
- Sides are stored as start and end, never left and right, so right-to-left pages turn round by themselves.

### 3.6 Versions

`design.version` is a whole number. `upgrade(v → v+1)` functions are pure and run when a document is read; the new form is stored at the next save. A stored revision is never rewritten. An
unknown newer version (after going back to an older Corlith) is drawn as "design off", with a notice to editors, and cannot be saved over. Each version keeps a
folder of sample documents that must open and compile for ever. Changing how a version compiles without changing the version is allowed only for a fix, and changes the file's name.

## 4. Styles

### 4.1 Values

| Type | Accepts | Becomes |
|---|---|---|
| Colour | a theme or site colour by name with optional opacity, or `#rrggbb` / `#rrggbbaa` | `var(--corlith-…)`, `color-mix(…)`, or hex. A theme colour falls back to the built-in look's: `var(--corlith-surface,var(--color-surface))` |
| Length | a whole number of thousandths and a unit from a list; a named size; `auto` where allowed; smallest–wanted–largest | `1.5rem`, `var(--corlith-size-l)`, `clamp(…)` |
| Sides and corners | 1 value for all, 2 for block and inline (sides only), or 4 from the block start and the start corner on | `padding`, or `padding-block` and `padding-inline`; corners by their logical names. Never left and right |
| Choice | one of the words listed for the property | the CSS word in the table |
| Font | a type style, or a family offered by the theme or `[[fonts]]` | `var(--corlith-type-…)` or the family's quoted name from the registry |
| Layers | up to 4 backgrounds, 4 shadows, 8 gradient stops, 8 transforms or filters | the CSS list |
| Shape | a name from the core's set | a fixed `polygon()`, `circle()` or an SVG drawn by the component |

There is no "other" value and no text field that reaches CSS. Numbers are whole thousandths so that Rust and TypeScript print them alike.

### 4.2 One table, two small compilers

`crates/corlith-design/properties.json` lists each property: name, value type, bounds, CSS output, which kinds and areas take it, inspector group, whether it may differ per device or state.
It is the only place a property is defined. Declarations are written in the table's order, so the order of keys in a document never changes the sheet. Checks, the compiler, the inspector and the reference page for developers are made from it.

- The **Rust compiler** makes what visitors get.
- The **TypeScript compiler** makes the canvas's styles, so dragging a slider needs no request. Compiling Rust to WebAssembly for the browser would avoid a second one,
  but needs `'wasm-unsafe-eval'` in the script policy, which is a weakening.
- Both read the table and the same samples (`crates/corlith-design/samples/`: values, refusals, whole designs, shared styles, with expected CSS written by hand). Each test suite fails on one
  different byte. `crates/corlith-design/tests/typescript.rs` sends random documents through both, running the TypeScript one in Node.
- The canvas needs its class names at once, and `crypto.subtle` is asynchronous and missing outside secure contexts, so the TypeScript compiler has a small SHA-256 of its own.
- WP0 wrote both compilers to prove this. WP2 and WP7 take them over.
- After a save the editor compares its CSS with the server's fingerprint. If they differ it uses the server's and reports it in the console and problems panel.

### 4.3 Output

One class for each distinct set of rules, named by its content: `d-` and ten characters of its SHA-256 in base 32. Two parts with the same look share one class and one rule. A class
per declaration would compress slightly better in CSS but put dozens of names on every element, in the HTML and again in the page's data, and the HTML budget is the tighter one.

```css
.d-k3f9q2m7xa{display:flex;flex-direction:column;gap:var(--corlith-size-l);padding:var(--corlith-size-xl);background-color:var(--corlith-surface)}
@media (max-width:767px){.d-k3f9q2m7xa{padding:var(--corlith-size-m)}}
```

Order in a sheet is fixed: looks by class name; in a look the base, then devices from wide to narrow, then hover, focus, active, selected. The order cannot matter between looks, since an area
has one class of its own. Two different rule sets with one name (a hash collision) make the compile fail.

- **Shared styles** are in the site's sheet as `.s-<name>`, in the order of the site's list, and apply to a part as a whole. The site's sheet is linked first, so a part's own look wins.
- **Names.** The site's sheet defines every `--corlith-size-*`, `-radius-*`, `-shadow-*`, `-type-*`, `-colour-*` and `-family-*` a design may use, from the table's built-in values and the site's own. A
  type style names its font family too: without one the browsers drop the whole `font` line.
- **Hover rules are also written for `:focus-visible`**, except properties that could hide or move the focus ring (`focus: false` in the table: opacity, filters, transform, blend…). Those would be
  overruled by `corlith-protect` in any case.
- **"Hide on"** is an exact range: hidden on the tablet does not mean hidden on the phone.
- **Backgrounds** are written with the `background` shorthand, so a device's or state's value replaces the whole; a plain colour may only be the last layer.

**Cascade.** Corlith's own stylesheet and theme stylesheets are unlayered today, so a theme rule with a strong selector beats a design. `app.css`, the token sheets and the served theme files go into
**one** layer, `corlith-look`; design sheets stay unlayered and so win whatever the selectors. `corlith-protect` is declared first and stays outside that layer (a block nested in it would be another
layer), so its important rules (reduced motion, the focus ring) still beat everything. Themes still may not write `@layer`. A theme's own `!important` beats a design; the canvas shows that, since it
loads the theme too.

Two layers, one for Corlith and one for themes, were planned first and **rejected by proof**: every theme rule would then beat every rule of Corlith's, whatever their selectors. The bundled theme looks
the same, but the theme of corlith.org does not (its rule for all links recolours the site's name), nor does any theme that styles bare elements. In one layer the two win and lose against each other as today.
The proof compares the computed style of every element, focused and hovered links included, on five kinds of page, wide and light, narrow and dark, in three engines: no difference.

### 4.4 Allowed CSS

The theme allow-list stays as it is for themes. The compiler has its own list in the same module: the theme's properties it needs, plus `backdrop-filter` and
`-webkit-text-stroke`. Its selectors are one class of the compiler's in one state, and `[open] > ` before one: the title of what is open, which only its parent says. Every compiled sheet is checked by `corlith_theme::css::filter` with that list before it is served; the check's own output, scoped to the theme's root, is not what is served. A refusal means a fault in the compiler: the page
is served without the sheet and the fault is logged.

`url()` is not on the list. What would need it is drawn by components instead:

| Wanted | Drawn as |
|---|---|
| Background picture | an `<img>` with empty alternative text behind the part: right size for the screen, late loading, and signed addresses of private files stay out of public CSS files |
| Repeated background | an SVG pattern |
| Fixed background | a fixed picture inside a clipped box |
| Edge shapes, divider patterns, text on a line | inline SVG from the core's own path data |
| Own mask | an SVG mask round the picture |

### 4.5 Serving

- `GET /design-styles/<revision>/<fingerprint>.css` for a page, header block or embedded block; `/design-styles/site/<fingerprint>.css` for site styles. Headers are those of theme files:
  immutable, `nosniff`, same-origin, `default-src 'none'; sandbox`, no cookies.
- Sheets are kept in the cache by fingerprint. After a miss the revision is compiled again, so an evicted entry never leaves a page without styles. A wrong fingerprint and an unknown revision give the same 404.
- After a Corlith update a page kept by an outside cache may ask for an old name. If the revision is the published one, the current sheet is sent with `no-cache`; otherwise 404.
- `PageStyles` adds the links on full loads and `syncStyles` on later visits, waiting for the sheet (at most half a second) before the new page is shown. No design sheet is linked on `Admin/*` or `Auth/*`.
- The author's preview has no revision: its sheet is stored in the cache for ten minutes under a random name bound to the working copy.

### 4.6 Site styles

One configuration document, `design.site`: extra colours, type styles, sizes, defaults per element, shared styles, devices, content width, large-view settings. It builds on the theme: the seven theme
colours and two fonts are the first entries and stay the theme's. It is changed through the authority gate, audited, exported and imported. Colour, type and size changes alter only
custom properties, so no page is compiled again. Changing a device's limit changes page sheets, which are compiled at the next request.

The theme keeps refusing colour pairs under 4.5:1. Free colours in a design cannot be refused in the same way, because what lies behind a text is not always known; the
problems panel computes what it can, and a site setting can make those findings block publishing.

### 4.7 Devices

Wide is the base; other devices are limits downwards (tablet 1,024 px and phone 767 px by default, up to seven sizes, wider screens as a lower limit). A value applies to
smaller devices until one of them changes it. "Hide on a device" is `display: none`: the content is still in the page and the inspector says so. Hiding *from people* is a condition, decided on the server (section 8.4).

## 5. Drawing pages

The `composition` presenter resolves files, items, listings and pieces per viewer as it does now and adds class names, elements and motion names to `ShownPart`. The design itself is never sent
to visitors. `CompositionView` draws all kinds.

**Starters instead of components.** Icon box, image box, testimonial, team member, info box, call to action, pricing table, feature list, logo grid, social links and links pages are starters. An
owner can take one apart, which a closed widget does not allow. The cost: a later improvement of a starter does not reach pages where it was already inserted. "Save as linked section" (a `block` item
with the embed part) is the answer where that matters.

**Scripts.** Everything is complete HTML from the server. Tabs show all panels, accordions are `<details>`, counters show their end value, slides are a scrolling row. Kinds that need more load
their own chunk when present on the page.

**Motion.** Effects are fixed `@keyframes` in a core file. Parts are visible without scripts: a small script marks only parts still below the window, then plays them as they
arrive. All of it is under the reduced-motion protection. Anything that moves by itself for more than five seconds has a pause button.

**Pictures.** `srcset` and `sizes` from the existing renditions, for all of Corlith, with `sizes` computed from the box widths where they are known; width and height always set.

**Budgets.** Today's home and item pages use 148.6 and 147.9 of 160 KiB, so there is little room.

| Page | Total, compressed | HTML | Design sheets | Extra scripts | Server drawing, p95 |
|---|---|---|---|---|---|
| Home and item (existing budgets) | 160 KiB | 24 KiB | none | at most 2 KiB more than now | 60 ms |
| Designed page: 80 parts, 8 kinds, one listing, tabs, slides (new, targets) | 192 KiB | 32 KiB | 14 KiB | 16 KiB | 60 ms |
| Designed page of a few parts (the simple page below) | 168 KiB | 24 KiB | 14 KiB | 16 KiB | 60 ms |
| Largest allowed page: 1,000 parts (new, target) | none | none | 60 KiB | 16 KiB | 250 ms |

Measured by WP0 (`node frontend/e2e/design-proofs/weights.ts`, compressed, in the way of `cargo xtask perf`). Parts, scripts and sheets are the real ones, with the parts' own sheets
among the design sheets and movement on the rich pages. The rich pages have a listing of six entries, with its own script and sheet:

| Page | Total | HTML | Design sheets | Extra scripts | Server drawing, p95 |
|---|---|---|---|---|---|
| Simple: 12 parts, 5 kinds | 162.3 KiB | 4.0 KiB | 4.3 KiB | 5.9 KiB | 5 ms |
| Rich: 80 parts, 8 kinds, listing, tabs, slides | 185.7 KiB | 13.1 KiB | 10.9 KiB | 12.1 KiB | 8 ms |
| The same, no two parts alike | 188.0 KiB | 14.1 KiB | 12.1 KiB | 12.1 KiB | 10 ms |
| 1,000 parts, no two alike | 240.1 KiB | 62.2 KiB | 23.9 KiB | 5.9 KiB | 25 ms |

The rich pages are 1.7 and 4.0 KiB over their target now, which is open. The rich page has 702 words, the simple one 174. The tight number is the first: everything WP4 adds to the code of every page has to fit in the 2 KiB allowed for home and item, so kinds that not every page has go in chunks of their own.

Pictures are outside these numbers, as now. The editor shows a page's weight against its budget. A page's words are sent twice, as HTML and as page data for React; section 13 names this as a risk.

## 6. The editor

`Admin/Design/Edit` at `/admin/content/<type>/<id>/design`, its own chunk, target 180 KiB compressed. No editor, drag or colour library is added.

```
┌ Close · title · devices · undo redo · saved 10:42 · Preview · Publish ▾ ┐
│ Add / Structure / Site styles │        Canvas          │ Content Style   │
│ (left, can be hidden)         │  (frame, any width)    │ More (inspector)│
└ Page › Opening › Heading ───────────────────────────── problems: 2 ─────┘
```

### 6.1 Canvas

| Option | Verdict |
|---|---|
| The preview page in a frame | Refused by `frame-ancestors 'none'` and `X-Frame-Options`. An exception for one route would be a weakening |
| Drawn in the admin document | The admin's styles leak in, and `@media` follows the window, not the canvas, so device editing would lie |
| **An empty frame filled through a React portal** | Chosen. The frame loads no page and no script. It links the site's stylesheets, has its own width for `@media`, and shares the editor's state and components |

The site's shell is drawn round the page from the preview's own data, faded and not selectable. Links and forms do nothing on the canvas.

Proven by WP0 in Chromium, Firefox and WebKit under the production policy (`frontend/e2e/design-proofs.spec.ts`; the working example is `frontend/e2e/design-proofs/{editor.tsx,canvas.ts}`). What it needs:

- **A constant `srcdoc`** holding only `<!DOCTYPE html>` and an empty document, filled after its `load` event. A frame without an address is in quirks mode, where sizes differ from the public page's, and what is put in before
  `load` is lost. Nothing is fetched, so `frame-ancestors` is not asked, and the frame takes the editor's policy and origin.
- **Live styles in a constructed stylesheet** of the *frame's* window (`adoptedStyleSheets`), one entry a look, replaced by `deleteRule` and `insertRule`. `style-src 'self'` allows it, as it does `element.style.setProperty`.
  A `<style>` element and a `style` attribute stay refused, and the proofs check that they are.
- **No class checks.** Elements of the frame are not `instanceof` the editor's `Element`; `RunEditor` lost marks and links that way until it asked for `nodeType`. Components may not use the global `document` or `window`, nor
  `instanceof` with a DOM class, only their element's document; a lint rule by WP6 enforces it. (`FocusRing` uses the global `document` and is not drawn on the canvas.)
- **Pointer capture for dragging.** The pressed element keeps the pointer in both directions over the frame's edge. Its events give points of its own window; for one in the frame add the frame's place, times the canvas's scale.
- **Handles lie over the page, never in its flow.** What moves the text at the first press, the editor's own messages above the canvas included, sends the second press of a double click elsewhere.
- **Keys.** React's events from the frame reach the editor's components, so F6, Tab and Escape are handled in one place. The canvas is one stop: focus that lands on a link of the page goes to the selected part.

Not proven: what real screen readers say across the frame's edge. Names, roles and the browser's accessibility tree are right, and axe finds nothing; VoiceOver, NVDA and Orca are still to be tried by a person (WP6 did not). Touch and pen dragging were not tried either: a finger scrolls the page and drags by the handle.

### 6.2 State and undo

- The document is held as a map from id to part, with parent and ordered children. Changes copy only the path they touch. A component subscribes to one part.
- Every change is a **command** (`insert`, `remove`, `move`, `set_content`, `set_style`, `set_part`, `set_page`) that returns its own reverse. Menus, keys, dragging, paste and tests use the same commands.
- Undo keeps 200 steps or 20 MB. Repeated changes of one setting within 800 ms join, as text does today. The history panel lists the commands by name.
- Site styles have their own undo list, since they are another document with another permission.
- The server decides what is valid. The editor checks the same limits to explain them early.

### 6.3 Large pages

Targets on the reference laptop with 1,000 parts: open in 1.5 s, a key press or slider step under 16 ms of script, a frame of dragging under 16 ms. Means: one-part updates, one rule replaced
per change, places measured once at the start of a drag and again after scrolling, a windowed structure list, and `content-visibility: auto` for far-away top-level parts on the canvas.

Measured with the public page's own components (`frontend/e2e/design-editor.spec.ts`, production build, 1,000 parts of eight kinds with no two looks alike; median and 95th percentile of 40, with React's drawing, style and
layout). It is an Apple laptop under heavy other load, not the reference one, which has still to be measured. The test fails when a median is over its target.

| | Open | Key press in a text | Slider step | Start of a drag | Frame of a drag |
|---|---|---|---|---|---|
| Chromium | 0.3 s | 2.7, 3.2 ms | 10, 10.6 ms | 4 ms | 0.1, 0.2 ms |
| Firefox | 0.3 s | 4, 5 ms | 5, 9 ms | 4 ms | under 1, 1 ms |
| WebKit | 0.3 s | 4, 5 ms | 13, 14 ms | 3 ms | under 1, 1 ms |

WebKit's slider has the least room. Its layout is sensitive: without `align-content: start` on the composition it laid out every part again at each change, and a key press took 75 ms.

Places are kept in the document's own coordinates, so scrolling asks for no new measuring. `content-visibility` was not needed and is not used: it would make the boxes of far parts guesses. The editor is 44 KiB compressed on top of the
code of every page (target 180 KiB, with the inspector, history and the rest still to come).

### 6.4 Saving

Autosave uses working copies: three seconds after the last change, one request at a time. Publishing uses the existing content update with the revision id, so permissions, hooks, stages, conflicts,
schedules and revisions are unchanged. The panel for earlier versions draws a stored revision on the canvas and names the parts added, removed, moved or changed, by id.

Listings, menus and pieces are drawn on the canvas by `POST /admin/content/{type}/{id}/design/render`: up to 60 parts at once, as a visitor who is not signed in gets them (never as the person designing), never stored, at most one request a second. The server holds an account to the same: as many requests as it may save drafts, counted by themselves.

**One budget for a page.** All listings of a response show 200 entries together, and its terms are counted for 200 terms, in the order of the page; the blocks in the theme's zones share what the page itself left. Items that are shown as entries (on the home page, a listing's page or a term's) bring no live parts. A listing that no longer fits is cut and leads to its own page, and one nothing is left for shows its heading and that link. "More" takes only what every listing of the page has left over, and then leads to the listing's own page; terms that no longer fit are shown without their numbers. The same choice in several places is looked up once, and all counts of a list are one query over the index of references. The designer lists the parts of which visitors see less among the problems of the page. One request for the canvas does no more than this either: it names the parts to ask for again (`later`).

**Pages of a listing.** `?list=<which>.<page>` is part of what a page is kept under, so it counts only when the page itself shows that listing with that many pages; anything else is the page itself.

### 6.5 Clipboard, drop and import

The editor writes its own JSON as text. Pasted or dropped data is read as text, parsed, held to limits and shape, given new ids, and stripped of what the person may not use; the server checks again on save. Formatted text
from elsewhere is read with an inert `DOMParser` document into runs, lists and headings, and never inserted. Files unknown to the site become marked empty places.

## 7. Working without a mouse or without sight

| Mouse | Keys and single presses | Spoken |
|---|---|---|
| Drag a new part in | Enter on it in the list adds it after the selected part; "Add here" opens the list at a place | "Button added after Heading, in Opening, 3 of 4" |
| Drag to move | `M` or "Move" starts moving: arrows go to the next valid place, into and out of boxes; Enter puts it down; Escape returns it. Or "Move to…" with the page's structure | each place, and why one is not allowed |
| Drag in the structure list | Alt with arrows, or the same commands | the new place |
| Drag a width | The handle is a separator with a value: arrows, Shift for larger steps; or type it | the value and unit |
| Drag a gradient stop, a crop point or a slider | a number field beside it, arrows on the handle | the value |
| Select several by dragging | Shift with arrows, Space in the structure list | how many are selected |
| Right-click | Menu key, Shift+F10, or the part's menu button | the menu |
| Reorder tabs, slides, items | up and down buttons | the new place |

- The structure list is a tree by the usual ARIA pattern. The canvas is one stop in the tab order; arrows move the selection; Enter edits; Escape goes up. F6 goes round the panels.
- Every dragging action also has a way with single presses, for WCAG 2.2 criterion 2.5.7. Handles are at least 24 px.
- Focus stays on what was moved. After deletion it goes to the next part. Nothing is announced for a pointer passing over.
- The editor itself is tested with axe in light and dark, at 200 % text, and in a right-to-left language.
- Generated pages keep reading order equal to page order; the inspector warns when `order` or a reversed direction makes them differ.

Single-letter keys work only while the canvas or structure list has focus, and can be turned off (criterion 2.1.4).

## 8. Parts from other packages

### 8.1 How a package adds one

It declares a piece, as in 0.3. The page stores `{ "kind": "piece", "id": "p1", "plugin": "events", "name": "calendar", "settings": { … } }`. The host calls the package, checks the `UiDocument` and draws it with the
core's nodes. This serves `forms`, `galleries`, `store_products`, `events`, `testimonials` and the rest with one mechanism. New in the manifest:

```toml
[[pieces]]
name = "calendar"
title = "Events calendar"
icon = "calendar"
category = "bookings"          # from a fixed list
keywords = ["dates", "agenda"]
sample = "samples/calendar.json"   # a UiDocument for the canvas and the list, checked at install
areas = ["title", "entry", "date"] # places the page's design may style
holds = "none"                     # or "parts": the page's own parts inside

[[pieces.settings]]
key = "view"
type = "choice"
choices = ["month", "week", "list"]
default = "month"
group = "content"
per_device = false
show_if = { key = "mode", is = "calendar" }
```

### 8.2 Style areas

A node in the reply may carry `area = "title"`. The host puts the design's class for that area on it. The package learns nothing about the design and cannot name a class. An undeclared area is ignored and logged. A package without areas
can still be styled as a whole.

### 8.3 Parts inside a piece

With `holds = "parts"` (a popup, a member-only box) the reply contains one `slot` node. The host fills it with the page's own parts, already checked for the viewer. The package never receives them.

### 8.4 Conditions

Conditions (0.3: signed in, roles, language, dates, device) are stored in `design.parts.<id>.conditions` and decided on the server before the page's data is made, also for a part inside a slot. A part
left out is absent from HTML, page data, search text and the API's viewer form. When `design.off` is set, conditions **still apply**: they are access, not looks. "Simplify" refuses to run while a
condition exists, until the person removes the part or the condition. Conditions on roles or sign-in make the page vary in the cache, as 0.3 pieces do.

### 8.5 Failure

A piece that fails, is too slow or was removed shows nothing to visitors and a card to editors. The part and its settings stay, so enabling the package again restores it. All pieces of one package on a page go in one call
(`pieces-render`, up to 20 on a page, as in ordinary content), under the existing time limit.

## 9. Security

| Threat | Defence | Test (written first, must fail without the defence) |
|---|---|---|
| CSS from a value (`red;}body{…`) | Closed types; no text reaches CSS; every sheet passes the filter | `style_values_cannot_leave_their_declaration`: hostile strings in every field; fuzz target `design_document` |
| Data sent out by CSS (`url()`, `@import`) | Neither can be written | `compiled_sheets_contain_no_address`, on all random documents |
| Script in links, SVG, clipboard | `check_link`; icons are path data; clipboard read without inserting | link and paste corpus; e2e with the production policy |
| A page part covers the site (false sign-in, hidden notice) | The page (`.site-main`) is one level of its own, below the site's header, announcement, preview notice and skip link, in the protected layer: whatever moves, turns or stacks a part, with `design.overlay` too, stays under them, and no theme lifts it. The site's messages lie above every part, and outside the element that has the page's own look. A designed block in a zone of the theme is contained: it shows nothing outside its own box, and its menus open in the flow. Only what a browser puts on top itself (an open dialog or popover) covers more; the one part that goes there without a press, a film that follows in the corner, has its size, place and containment in the protected layer. Fixed, sticky and stacking need `design.overlay`; designs never on `Auth/*`; no password fields | `overlay_needs_permission`; `frontend/e2e/design-cover.spec.ts`: a false "Log in" laid over the header in six ways, with a theme that lifts the page; the same in blocks of three zones; a film in the corner; a page look that hides the page |
| Anchor names that shadow page globals | Pattern, uniqueness, a reserved list, and no core script reads globals by id | `reserved_anchors_are_refused` |
| Conditions bypassed | Decided on the server; kept when the design is off | hidden words are searched for in HTML, data, API, search and sheet, for every condition |
| "Change content only" bypassed by a made-up request | The server compares stored and sent documents by part id | property test: any accepted change differs only in content |
| A plugin adds or changes parts | The composition rules: `load_may_rewrite` is false, `hook_introduced` refuses | the existing tests, repeated with designs |
| Hostile starter or kit | Same checks as a page; zip limits on files, sizes and ratio; names never become paths; pictures through the media library; nothing applied before a summary is confirmed | zip bomb, path, oversize, unknown version, wrong picture type |
| Page too heavy for the server | Limits in 3.3, checked before parsing; one compile per fingerprint | largest page and refused larger ones, timed |
| Draft styles found by guessing | Name needs the content's hash; equal 404s; no cookies | `sheets_of_drafts_are_not_found` |
| Private pictures in public files | No address in CSS; pictures resolved per viewer | private background as visitor and as member |
| Site styles changed by an editor | Own permission, authority gate, audit | refusal and audit tests |
| Hidden words for search engines | Hiding per device is shown in the structure list and problems panel | panel test. Not prevented |

## 10. Who may do what

| Permission | Allows |
|---|---|
| `design.use` | Open the designer and change structure and look, on items the person may edit |
| (none, with edit rights on the item) | Change content only: words, pictures, links, and settings marked as content |
| `design.overlay` | Fixed and sticky position, stacking: over the page, never over the site's header and notices (section 9). What such a part and the parts inside it say, and where they lead, needs it too; others may change its look and take it away. The same goes for its translations: without the permission they keep the original's words there, or those somebody with it gave them |
| `design.site.administer` | Site styles and shared styles, which parts are offered, and counting where they are used |
| `design.starters` | Keep sections, pages and usual looks for others; rename, remove and import them |

What is on offer limits what a person may **add**. A part already on a page stays and can still be edited, so switching one off never breaks a page. No permission lets anyone type CSS, HTML or a script. No role but an administrator's holds any of them until it is given.

## 11. What interface 0.3 lacks

| Gap (checklist) | Addition proposed |
|---|---|
| G1 editing surface | None: the designer is core, switched on for each field |
| G2 starters and kits | `[[starters]] name, title, category, keywords, file` and `[[kits]]`: JSON checked at install, unknown to pages after insertion |
| G3 describing a piece | The manifest keys in 8.1, and setting types `link`, `media`, `icon`, `item`, `repeat`, `length` |
| G4 style areas | `areas` in the manifest, `area` on nodes |
| G5 parts inside | `holds = "parts"` and a `slot` node |
| G6 many pieces | `pieces-render(list)`; the single hook stays as the fallback |
| G7 conditions | Section 8.4: stored in the page, decided by the host |
| G8 page behind the gate | `site:gate` serves the chosen page's own sheets and pictures, and nothing else |

These are additions; no 0.3 guest changes. They should enter 0.3 before it is frozen if there is time, or follow as a minor version under the stability policy.

## 12. Build plan

Fourteen packages of work. Each file has one owner. An owner who needs a change in another's file asks for it; the shared files at the end of this section are changed only by the person who joins the work.

**Wave 1** WP0. **Wave 2** WP1, WP2. **Wave 3** WP3, WP4, WP6. **Wave 4** WP5, WP7, WP8, WP9, WP10, WP11. **Wave 5** WP12. **Wave 6** WP13.

| WP | Work | Owns | Needs | Accepted when |
|---|---|---|---|---|
| 0 | Proofs and contract | `crates/corlith-design/properties.json`, `crates/corlith-design/samples/`, `frontend/src/types/design.ts`, `docs/PAGES.md` (section "Designer"), `frontend/e2e/design-proofs.spec.ts`, `frontend/e2e/design-proofs/**` | none | Done: in three engines under the production policy the frame, live styles in it, its `@media` width, and layer order |
| 1 | Model, checks, conversion, versions, content-only comparison | `crates/corlith-composition/**` | 0 | Old values keep their bytes; both round-trip properties; every limit has a test just below and above; plain form for each kind |
| 2 | Style types and compiler | `crates/corlith-design/{src,tests,examples,fuzz}/**` (WP0 left a working compiler; the CSS check, caching limits and speed remain), `crates/corlith-theme/src/css.rs` | 0 | Sample file exact; section 9's CSS tests; 1,000 parts compiled in under 50 ms (target) |
| 3 | Serving, site styles, layers, words of new parts for search, the site's icon | `crates/corlith-kernel/src/design/{mod,site,serve,render}.rs`, `crates/corlith-kernel/src/{composition,display,search}.rs`, `crates/corlith-kernel/src/themes/**`, `crates/corlith-theme/src/compile.rs`, `frontend/src/styles/app.css`, `frontend/src/lib/theme.ts` | 1, 2 | Sheets survive an emptied cache; equal 404s; protections still hold (`protections.test.ts`); bundled themes look the same (`design-proofs.spec.ts`, "layers", then run on the real sheets); words, page values and the web API withhold parts with conditions and the raw design, by test, **before** a design can be enabled on any field (below) |
| 4 | Public parts: layout, basic, media, pictures by screen size | `frontend/src/components/{CompositionView,RenderTree}.tsx`, `frontend/src/components/parts/basic/**`, `frontend/src/styles/parts-basic.css` | 1 | Server and browser drawing equal; axe on every kind; works without scripts |
| 5 | Public parts: with parts inside, values, words that change, motion | `frontend/src/components/parts/active/**`, `frontend/src/lib/motion.ts`, `frontend/src/styles/{parts-active,motion}.css` | 4 | Keyboard rules per kind; reduced motion; pause buttons; own chunks only when used |
| 6 | Editor: state, commands, canvas, selecting, dragging, keys, saving | `frontend/src/pages/Admin/Design/Edit.tsx`, `frontend/src/design/{store,canvas,move,save}/**`, `crates/corlith-admin/src/design.rs` | 1, 0 | Every command undone exactly (property test); the whole table in section 7 by keyboard and by pointer in Playwright; 6.3 measured |
| 7 | Inspector: controls, colours, devices, states; TypeScript compiler; site styles panel | `frontend/src/design/{inspector,controls,compile,site}/**` | 2, 3, 6 | (`compile/` exists, from WP0.) Same bytes as Rust on samples and random documents; every property in the table has a control; axe |
| 8 | Add list, structure, finder, history, clipboard, problems, preferences | `frontend/src/design/{add,structure,finder,history,clipboard,problems,prefs}/**` | 6 | Paste corpus; revision comparison; each problem leads to its part |
| 9 | Starters, files, kits, declared tools, the converter for imported pages | `crates/corlith-kernel/src/design/{starters,transfer,kits,convert}.rs`, `crates/corlith-kernel/src/tools/design.rs`, `crates/corlith-admin/src/design_starters.rs`, `frontend/src/pages/Admin/Design/Starters/**`, `frontend/src/design/starters/**` | 3, 6 | Export then import gives an equal page; hostile file tests; removing a kit leaves changed and used things |
| 10 | Access, content-only mode, translations, conditions | `crates/corlith-kernel/src/design/{access,follow,conditions}.rs`, `frontend/src/pages/Admin/Design/Access.tsx`, `frontend/src/components/Composer.tsx` | 3, 6 | Section 9's access tests; following and own designs; ordinary editor keeps designs |
| 11 | Pieces as parts; live parts | `crates/corlith-plugin/src/{pieces,design}.rs`, `wit/plugin.wit` and the SDK copy, `crates/corlith-kernel/src/design/{pieces,live}.rs`, `frontend/src/components/parts/live/**`, `frontend/src/design/pieces/**` | 3, 4, interface 0.3 merged | A sample package with every setting type, an area and a slot; 20 pieces in one call; failing package isolated |
| 12 | Ready-made sections and pages, and the content type for designed pages | `frontend/src/design/starters/**`, `crates/corlith-kernel/src/system.rs` | 7, 8, 9, 10, 11 | Each starter passes axe and the problems panel in every bundled theme, at three widths, both reading directions |
| 13 | Budgets, whole journeys, documents, security review | `xtask/src/main.rs`, `xtask/perf/**`, `frontend/e2e/design.spec.ts`, `docs/guide/designer.md` | all | Section 5's budgets enforced; a page built by keyboard only; review of section 9 by someone who built none of it |

The components of 0.3's own nodes (`UiDocumentView.tsx` and what it uses) belong to the interface work; WP4 and WP5 use them and ask for extensions there. After WP0 the contract (`properties.json`, the samples, `frontend/src/types/design.ts`, the "Designer" section of PAGES.md) belongs to whoever joins the work: a package that needs a change asks, and both compilers, the samples and the types change in one commit. Changed only when joining: `docs/ARCHITECTURE.md`, `docs/ROADMAP.md`, `frontend/src/types/contract.ts`, route lists, `Cargo.toml`. Messages go in new files per WP (`admin/design_<area>.ftl`, `public/parts.ftl`).

**Passed on by WP1 and WP2.** What the model and the compiler leave to their callers:

- **WP3, before anything else.** Search, page values (the props a page is sent) and the web API read the stored composition, not the presenter's output. Until they leave out the parts with conditions, with the parts inside them, and
  the raw `design`, a design would publish what its conditions keep back. So no field's settings may allow a design, in a release or by an administrator, before that is done. Acceptance test: for every condition, with the design
  on, off, followed and of a newer version, hidden words and the design's own words (names, conditions) are looked for in HTML, page data, search results and excerpts and the API as a visitor who fails the condition, and not found.
- **WP3, sheets.** Compile only with `corlith_design::compile_page`, giving it `corlith_theme::css::check_design`; `compile` alone has neither limits nor the check. Use `source_key` as the cache's key for a design with its devices.
  `check_design` takes only the compiler's classes, so the custom properties the site's sheet defines need a check of their own. The model measures a sheet with the table's devices; with a site's own devices it may be larger, so
  the limit is checked again (`compile_page` does) and a page over it is shown without its sheet and reported, also when the site's devices change.
- **WP3, layers.** `.skip-link` has `z-index: 10` and a design may stack up to 50 (`css::DESIGN_MAX_STACK`): raise it, and whatever else must stay on top, above that.
- **WP3, text formats.** `check_links` is called with `InlineRules`, under which no designed mark, colour, telephone or anchor link is allowed in text. For fields with a design pass `DesignedRules` made from the text format. No
  format has an element for a colour, so WP3 also decides which formats allow one.
- **Done by WP3:** the acceptance test is `crates/corlith-admin/tests/design_withheld.rs` (private files: `crates/corlith-kernel/tests/design.rs`). Whatever hands an item's values to someone who may not edit it must pass
  `design::render::withhold` or `prepare` first; a new way out needs the call and a line in that test. **WP10** decides conditions in one place, `shown_to_anyone` there, which now meets none; a condition decided for a person must
  then also vary the page cache, and the search index, which is one for everybody, keeps leaving such parts out.
- **Whoever saves a composition** (WP3's hooks; WP6 and WP10 through them): `versions::may_replace(stored, sent)` on every save, so a design of a newer version is not overwritten; `content_only` when the person has no `design.use`.
- **WP10, the ordinary editor:** `drop_orphans` after it removes parts, or the save is refused for entries without a part.
- **WP4:** the seven colours of runs as fixed classes in `parts-basic.css`.

**First usable step:** WP0–4, 6 and 7 give boxes, basic parts, styles, devices, undo and saving. It is worth trying with an owner there, before waves 4 to 6.

**Documents to change with the work.** ARCHITECTURE.md: "Rich interfaces" and "Packages" (section 2 above), Compositions (kinds, limits), Themes (layers). It also says that deleting an embedded item is refused;
the code leaves the embed dangling instead (`corlith-entity/src/service.rs`, review C7). That sentence needs correcting, and since linked sections use embeds, deleting a block should
first show which pages use it.

## 13. Open risks

1. **Size.** 262 rows are to be built, 242 of them in the core. This is the largest single feature so far, and the core must maintain it. The first usable step limits the bet.
2. **The canvas frame** is proven in three engines (section 6.1). Real screen readers and touch are not yet tried.
3. **Two compilers** can drift. The shared table, samples and random comparison make it visible, not impossible.
4. **HTML weight.** Words are sent as HTML and as page data. A rich page of 700 words measured 7 to 8 KiB of the 32, so this is no longer expected to bind; a very long page may still pass it. If so, parts that never change in the browser should be left out of the page data; that is a change to how Corlith hydrates and is not planned here.
5. **Layers.** One shared layer keeps the cascade between Corlith and themes as it is (section 4.3). What changes is only that unlayered rules, which will be design sheets alone, beat both.
6. **Free colours** allow poor contrast. The panel warns; only a site setting blocks.
7. **Autosave of large pages** sends up to 768 KiB each time. If measured as a problem, send changes only.
8. **0.3 is still being built.** WP11 follows its nodes; a late change there costs here.
9. **Starters need a designer's eye.** Tests show that they are accessible and light, not that they are beautiful.
10. **Taste of owners.** People who know Elementor expect to type CSS. They cannot here, and some will not accept it.

## 14. What does not reach parity

- **Refused by Corlith's rules:** typed HTML, CSS and scripts, class names and free attributes on parts, the widget builder that uses them, Lottie files, sign-in forms inside a page, networks' own feeds by script, and lifting upload checks.
- **Not met:** Markdown copies of pages for AI readers.
- **Met in part:** SoundCloud (loads after a press, provider's look), frosted glass (no bending of light), section-by-section scrolling (gentle snapping only), shrinking headers, editing by an assistant (drafts through declared tools).
- **Fewer choices:** 16 entrance and 12 hover effects of our own instead of about 37 and 25; at least 72 starters against a vendor library of far more, and more icons only with `icons`.
- **Different by intent:** outside video never starts by itself or plays as a background; maps come from tiles the site serves, so no street view or satellite unless the chosen tile provider has it; whole-widget settings are replaced by starters made of parts.
- **Depends on others:** forms, shop, events, reviews, popups and the holding page are as good as their packages.
- **Bringing Elementor pages** will be partial: layout, text, pictures and common widgets convert; add-on widgets, typed code and paid features are listed for the owner.
