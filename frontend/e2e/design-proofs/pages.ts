/** Public pages as the server would send them: what the layers are compared on, and what is weighed. */
import type { Page } from "@inertiajs/core";
import { TABLE } from "../../src/design/compile/compile.ts";
import type { ShownPart } from "../../src/types/contract";
import type { Device, ShownDesignedPart } from "../../src/types/design";

export interface ServedTheme {
  id: string;
  classes: string[];
  tokens: string;
  stylesheet: string;
}

/** What the site's sheet says of `devices`, as `on_screen` of the server's `design/site.rs` writes it. */
export const screensSheet = (devices: readonly Device[]): string =>
  devices.map(({ name, min, max }) => `@media ${[...(min === undefined ? [] : [`(min-width:${min}px)`]), ...(max === undefined ? [] : [`(max-width:${max}px)`])].join(" and ")}{${TABLE.screens.map((rule) => rule.replaceAll("@", name.replaceAll("_", "-"))).join("")}}`).join("");

const PICTURE = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
const link = (id: string, title: string, children: object[] = []) => ({ id, title, href: `/${id}`, external: false, active: id === "news", in_trail: false, children });

const LAYOUT = {
  canonical_url: "https://example.org/",
  menus: { main: [link("about", "About", [link("people", "People")]), link("news", "News"), link("contact", "Contact")], footer: [link("privacy", "Privacy")] },
  breadcrumbs: [{ title: "Home", href: "/" }, { title: "News", href: "/news" }, { title: "This page", href: null }],
  languages: [
    { code: "en", name: "English", rtl: false, href: "/", current: true, available: true },
    { code: "de", name: "Deutsch", rtl: false, href: "/de", current: false, available: true },
  ],
  meta: { title: "Page", description: "", noindex: false, og: { title: "Page", description: "", type: "website", url: "https://example.org/", site_name: "Bakery" } },
  zones: {
    announcement: [{ kind: "text", id: "notice", title: null, text: "Closed on Mondays." }],
    sidebar_end: [
      { kind: "text", id: "hours", title: "Opening hours", text: "Tuesday to Sunday, 7 to 5." },
      { kind: "terms", id: "topics", title: "Topics", terms: [{ id: "bread", title: "Bread", href: "/topics/bread" }] },
      { kind: "search", id: "find", title: "Search", action: "/search" },
    ],
  },
};

function page(component: string, props: Record<string, unknown>, theme: ServedTheme): Page {
  return {
    component,
    props: {
      site: { name: "Bakery" },
      auth: { user: null, roles: ["anonymous"], permissions: [], is_admin: false },
      menu: [],
      errors: {},
      theme: {
        id: theme.id,
        version: "1.0.0",
        preview: false,
        stylesheets: ["/theme-assets/theme.css"],
        tokens: "/theme-tokens/tokens.css",
        account_tokens: "/theme-tokens/tokens.css",
        classes: theme.classes,
        zones: ["announcement", "header", "navigation", "feature", "before_content", "after_content", "sidebar_end", "footer"],
        arrangements: { home: "single", item: "sidebar_end", term: "sidebar_end", error: "single", account: "single" },
        logo: null,
      },
      ...props,
    },
    url: "/",
    version: "proof",
    encryptHistory: false,
    clearHistory: false,
  } as unknown as Page;
}

const entity = (index: number, title = `Article ${index}`) => ({
  id: `0190a000-0000-7000-8000-${String(index).padStart(12, "0")}`,
  entity_type: "content",
  subtype: "article",
  title,
  published: true,
  owner: "editor",
  updated_at: "2026-12-01T09:00:00Z",
  revision_id: "0190a000-0000-7000-8000-0000000000bb",
  created_at: "2026-12-01T09:00:00Z",
  fields: {},
});
export const tree = (id: string, parts: readonly (ShownPart | ShownDesignedPart)[]) => ({
  entity_type: "content",
  subtype: "article",
  id,
  presentation: "full",
  items: [{ kind: "field", key: "body", field: "body", label: "Body", label_position: "top", multiple: false, note: "A note.", values: [{ kind: "composition", parts }] }],
});

/** One item whose body is `parts`. */
export function item(title: string, parts: readonly (ShownPart | ShownDesignedPart)[], theme: ServedTheme, props: Record<string, unknown> = {}): Page {
  const shown = entity(1, title);
  return page(
    "Site/Entity",
    {
      subtype: { entity_type: "content", name: "article", label: "Article", description: "", fields: [] },
      entity: shown,
      display: tree(shown.id, parts),
      markup: {},
      media: {},
      urls: {},
      layout: LAYOUT,
      ...props,
    },
    theme,
  );
}

const text = "A sentence with a few words in it, long enough to wrap on a narrow screen.";
/** Every kind of part there is now. */
const EVERY_PART: ShownPart[] = [
  { part: "heading", level: 2, runs: [{ text: "A heading" }] },
  { part: "paragraph", runs: [{ text }, { text: "strong", marks: ["strong"] }, { text: "code", marks: ["code"] }, { text: "a link", link: "/news" }] },
  { part: "list", ordered: false, items: [[{ text: "One" }], [{ text: "Two", link: "/two" }]] },
  { part: "list", ordered: true, items: [[{ text: "One" }]] },
  { part: "quote", runs: [{ text }], citation: "Someone" },
  { part: "code", text: "let bread = flour + water;" },
  { part: "separator" },
  { part: "media", node: { kind: "image", file: "f", alt: "A loaf" }, caption: [{ text: "A loaf" }] },
  { part: "columns", columns: [[{ part: "heading", level: 3, runs: [{ text: "Left" }] }], [{ part: "paragraph", runs: [{ text }] }]] },
  { part: "group", label: "A group", parts: [{ part: "paragraph", runs: [{ text }] }] },
  { part: "table", header: true, rows: [[[{ text: "Day" }], [{ text: "Hours" }]], [[{ text: "Tuesday" }], [{ text: "7 to 5" }]]] },
];
const FILE = { id: "f", filename: "loaf.gif", mime: "image/gif", size: 43, width: 300, height: 200, visibility: "public", image: true, url: PICTURE, renditions: {}, created_at: "2026-12-01T09:00:00Z" };

/** The kinds of public page a theme styles, and one it may not. */
export function publicPages(theme: ServedTheme): Record<string, Page> {
  const items = [entity(1), entity(2), entity(3)];
  const displays = Object.fromEntries(items.map((entry) => [entry.id, tree(entry.id, [{ part: "paragraph", runs: [{ text }] }])]));
  const context = { markup: {}, media: {}, urls: {} };
  return {
    home: page("Site/Home", { items: { items, total: 40, limit: 3, offset: 3 }, displays, ...context, layout: LAYOUT }, theme),
    item: item("A page of every part", EVERY_PART, theme, { media: { f: FILE } }),
    search: page(
      "Site/Search",
      { search: { query: "bread", action: "/search", throttled: null }, found: { items: [], terms: ["bread"], total: 0, page: 1, page_size: 10, pages: 0, more: false }, layout: LAYOUT },
      theme,
    ),
    error: page("Error", { status: 404, message: "Nothing here." }, theme),
    login: page("Auth/Login", { accounts: { registration: true, password_reset: true }, errors: { identifier: "Wrong." } }, theme),
  };
}
