# Writing a theme

A Corlith theme decides how a site's public pages look: colours, fonts, spacing, which areas
(zones) the pages have and how the main area of each kind of page is arranged. It does not
decide what runs. Corlith's own components draw every page; a theme is **data** — a manifest,
stylesheets, images and fonts — and everything in it is checked before it is installed and again
whenever it is used. This is what lets a site install a theme written by someone it does not
know.

The default theme, `themes/harbour/`, is a complete example to copy. `corlith scaffold theme my_theme`
makes such a copy under your own name.

## The package

A theme is a package like a plugin, with `kind = "theme"` and no `plugin.wasm`:

```text
my-theme/
  plugin.toml          # the manifest
  assets/
    theme.css          # stylesheets the manifest lists
    img/wave.svg       # images and fonts the stylesheets use
    fonts/serif.woff2
    LICENSE.txt
```

```toml
kind = "theme"
id = "my_theme"            # lower case letters, digits, `_`; unique among plugins and themes
name = "My theme"
version = "1.0.0"
api_version = "0.2"
description = "Calm and readable."
author = "You"
license = "Apache-2.0"

[theme]
stylesheets = ["theme.css"]                       # under assets/, applied in this order
zones = ["header", "navigation", "sidebar_end", "footer"]
arrangements = { item = "sidebar_end" }           # per kind of page; others are "single"

[[theme.fonts]]
family = "Serif Display"
file = "fonts/serif.woff2"
weight = 400                                      # 100 … 900
style = "normal"                                  # or "italic"

[theme.tokens]                                    # defaults of the settings
text = "#1c2430"
muted = "#4a5566"
background = "#fbfbf8"
surface = "#eef2f1"
accent = "#0e5a63"
accent_text = "#ffffff"
link = "#0b5d8f"
body_font = "system"                              # a family above, or system / sans / serif / mono
heading_font = "Serif Display"

[theme.options.density]                           # options of your own
type = "choice"
title = "Spacing"
choices = ["comfortable", "compact"]
default = "comfortable"

[theme.options.banded_header]
type = "boolean"
title = "Coloured header band"
default = true
```

A theme declares no capabilities, hooks, routes, permissions, settings (`[config]`),
dependencies or `security_critical`: the manifest is refused if it does. A theme that needs to
*compute* something is a plugin; a plugin can add pieces to the zones (see below).

## Zones, arrangements and page kinds

**Zones** are the areas pieces can be placed into. Name the ones your pages have:

| Zone | Where | Default content |
|---|---|---|
| `announcement` | a band above everything | — |
| `header` | the top of the page | the site's name and logo |
| `navigation` | in the header | the `main` menu |
| `feature` | between the header and the content | — |
| `before_content`, `after_content` | inside the main area, around the page's content | — |
| `sidebar_start`, `sidebar_end` | beside the content, in arrangements that have them | — |
| `footer` | the bottom of the page | the `footer` menu and the site's name |

**Arrangements** lay out the main area: `single`, `sidebar_start`, `sidebar_end`,
`two_sidebars`. Choose one per **page kind**: `home` (whatever `/` shows: the list, an item or a
listing), `item` (an item's page and its preview), `term`, `listing`, `search`, `error`,
`account` (sign-in, sign-up and password pages). An arrangement that shows a sidebar needs that
zone in `zones`.

## The page you are styling

Every public page has this structure (classes and attributes you can rely on; nothing else is
promised):

```html
<div class="corlith-site corlith-themed theme-density-comfortable theme-banded_header"
     data-kind="item" data-arrangement="sidebar_end">
  <a class="skip-link" href="#main">Skip to main content</a>
  <div class="zone" data-zone="announcement" role="region">…</div>
  <header class="site-header" data-zone="header">
    <div class="site-branding"><a class="site-branding__link"><img class="site-branding__logo"> <span class="site-branding__name"></span></a></div>
    <div class="site-navigation" data-zone="navigation"><nav><ul class="nav-tree">…</ul></nav></div>
    <nav class="account-nav">…</nav>
  </header>
  <div class="zone" data-zone="feature" role="region">…</div>
  <div class="site-body">
    <aside class="site-sidebar zone" data-zone="sidebar_start">…</aside>
    <main id="main" class="site-main">
      <div class="zone" data-zone="before_content">…</div>
      … the page's content …
      <div class="zone" data-zone="after_content">…</div>
    </main>
    <aside class="site-sidebar zone" data-zone="sidebar_end">…</aside>
  </div>
  <footer class="site-footer" data-zone="footer">…</footer>
</div>
```

The messages of the site come first in `main`. On a page with a look of its own, everything after
them is in one more element, `<div class="site-page">`.

Pieces are `<section class="piece" data-piece="text|terms|content|listing|plugin">` with an
`<h2 class="piece-title">` when they have a heading; menus are `<nav class="piece--menu">`.

## Stylesheets

Your stylesheets are never served as you wrote them. Corlith parses them, checks every part, and
writes them out again — inside the theme's scope and with every `url()` pointing at your own
fingerprinted files. A stylesheet with anything outside the rules is refused as a whole, with
every reason and its line number (`corlith theme check` prints them).

- **Scope.** Every rule applies inside `.corlith-themed`. `html`, `body` and `:root` may start a
  selector and then mean that root (`body { background: … }` styles the page). Your rules never
  reach the administration. They do apply on the sign-in, sign-up and password pages, so check
  those pages: a rule for `input` or `#password` changes the field people type a password into.
- **At-rules:** `@media`, `@supports` and `@keyframes` (names start with `theme-`). No
  `@import` (list every stylesheet in the manifest), no `@font-face` (declare fonts in
  `[[theme.fonts]]`), nothing else.
- **`url()`** names an image or font of your package by a relative path (`url(img/wave.svg)`,
  `url(../fonts/a.woff2)`), never another site, `data:`, a query or a fragment.
- **Selectors:** element names, classes (not starting `corlith-`), ids, `*`, the usual
  combinators, user-action and structural pseudo-classes (`:hover`, `:focus-visible`,
  `:nth-child()`, `:not()`, `:is()`, `:where()`, `:has()`, …), `::before`, `::after`,
  `::marker`, `::placeholder`, `::selection`, `::first-line`, `::first-letter`. Attribute
  selectors test presentational state only: `aria-current`, `aria-expanded` and the other
  `aria-*` states, `dir`, `lang`, `role`, `hidden`, `open`, `disabled`, and Corlith's
  `data-zone`, `data-piece`, `data-kind`, `data-arrangement`. Nothing tests form values, names,
  types or addresses. A form field can still be reached by its id, its element name or its place
  on the page.
- **Properties and functions:** the common layout, box, typography, colour, background, border,
  grid, flex, transform, transition and animation properties; colour functions, `var()`,
  `calc()`, `min()`/`max()`/`clamp()`, gradients, transforms, filters, `repeat()`/`minmax()`,
  `counter()`, `cubic-bezier()`, `steps()`. No `expression()`, `behavior`, `-moz-binding`,
  `attr()`, `image-set()`, `element()`, `paint()`. No nested rules.
- **Reserved for accessibility:** `!important` on `animation…`, `transition…`, `scroll-behavior`
  and `outline…` is refused — visitors who ask for reduced motion get it (on every element and
  pseudo-element, delays included), and keyboard focus stays visible whatever your stylesheet
  says (style focus with `outline-offset`, colours via the `accent` token, or a focus ring that
  does not replace the outline). The focused element is never clipped, filtered, faded, hidden,
  transitioned or moved (Corlith resets `clip-path`, `filter`, `opacity`, `visibility`,
  `transition`, `transform`, `translate`, `scale` and `rotate` on it), and a rule about focus
  (`:focus`, `:focus-visible`, `:focus-within`) may not set `clip-path`, `clip`, `contain`,
  `display`, `filter`, `mask…`, `opacity`, `overflow…`, `position`, `inset…`, `top`, `right`,
  `bottom`, `left`, `margin…`, `transform…`, `translate`, `scale`, `rotate`, `transition…`,
  `visibility` or `z-index` at all: the stylesheet is refused.
- **The focus indicator is Corlith's, outside your reach.** Besides the element's own outline,
  Corlith draws a two-tone ring (white inside black) around the element with keyboard focus in
  an element beside the themed root: your selectors cannot reach it (they are scoped to the
  root), nothing you clip or cover can hide it (the root is its own stacking context below it),
  and one of its two tones contrasts with any colour under it. It follows the element's box;
  an element your stylesheet places off-screen is ringed off-screen too.
- **Custom properties** of your own are fine (`--wave-height: 3rem`); `--corlith-…` ones are
  the settings' and cannot be declared.
- **Limits:** 256 KiB a stylesheet, 5 000 rules, plain identifiers (letters, digits, `_`, `-`).

## Design tokens and options

Read the settings with custom properties; Corlith writes them on `.corlith-site` from the site's
settings (or your defaults):

| Token | Custom property |
|---|---|
| `text`, `muted`, `background`, `surface`, `accent`, `accent_text`, `link` | `--corlith-text`, `--corlith-muted`, `--corlith-background`, `--corlith-surface`, `--corlith-accent`, `--corlith-accent-text`, `--corlith-link` |
| `body_font`, `heading_font` | `--corlith-font-body`, `--corlith-font-heading` |

Every text pair must reach WCAG AA contrast (4.5:1): `text`, `muted` and `link` on `background`
and on `surface`, `accent_text` on `accent`. Your defaults are checked at install; a site
builder's settings are checked when saved. Corlith's own error, success and notice colours follow
your `background` (its light or dark set, and your `text` where its own colour would not reach
4.5:1), so error messages stay readable on any background you choose.

Options become classes on the root: a choice `density = "compact"` is `theme-density-compact`, a
boolean that is on is `theme-banded_header`. A selector that starts with option classes only
qualifies the root itself: `.theme-banded_header .site-header` is written out as
`.corlith-themed.theme-banded_header .site-header`.

So does one that starts with the page's kind or arrangement, alone or together with option
classes: `[data-kind="item"] .entity__header` styles item pages only, and
`[data-kind="home"][data-arrangement="single"] > .site-body` the home page without sidebars.

### A dark colour set

Visitors whose system asks for a dark colour scheme get your dark colours, if you give any:

```toml
[theme.dark]
background = "#101418"
surface = "#1b2128"
text = "#e8eaed"
```

Only colour tokens go here; a token left out takes Corlith's own dark value, not your light
one. The same contrast pairs are checked. A site builder can change the dark colours, or give
a dark set to a theme without one, on the theme's settings page. The custom properties are the
same, so a stylesheet that uses them needs nothing more.

## Files

Stylesheets you list, PNG, JPEG, GIF, WebP, SVG (no scripts, event attributes, external
references or `foreignObject`), WOFF2, WOFF, TTF, OTF and `.txt` files. Each is checked by its
contents, not only its name. File names are letters, digits, `.`, `_` and `-`; at most 2 MiB a
file, 256 files and 16 MiB a theme.

## Languages

A theme draws no text of its own: every word on a page comes from Corlith's components, in the
page's language, and every page names its language and direction (`lang`, and `dir="rtl"` for
right-to-left languages). Write stylesheets with logical properties (`margin-inline-start`,
`padding-inline`, `inset-inline-end`, `text-align: start`) so a page reads correctly in both
directions. A theme package may declare `[catalogues]` like a plugin (see the plugin authoring
guide, "Translating a package"); they are checked the same way. Translating a theme's option
labels through them is not built yet (roadmap open item).

## Checking, packing and signing

```sh
corlith theme check my-theme                       # every check an install makes, no site needed
corlith plugin keygen --out keys                   # once
corlith plugin pack my-theme --key keys/signing.key --out my-theme.tar.gz
corlith plugin verify my-theme.tar.gz --trust @keys/signing.pub
```

A site installs your theme like a plugin (it must trust your key), reviews and enables it, may
preview it in an administrator's session, and then uses it. A new version that only changes the
contents of files you already had replaces the running one at once (after the same checks); one
that **adds** a stylesheet, a font, a zone or an option waits for the site's review, like a plugin
upgrade that asks for more. Sites can roll back to the previous version.

## Pieces from a plugin

A theme cannot add content. A plugin can offer pieces: declare the hook `<plugin id>.piece` in
its manifest and answer `{ "items": [{ "text": "…", "href": "/a/path" }] }` (at most 20 items,
plain text, paths of the site or `https://` addresses). It receives the piece's name and the
page's kind and path, never the visitor. Anything else in the reply — markup, other keys, script
addresses — leaves the piece out. Site builders place it in a zone like any piece.
