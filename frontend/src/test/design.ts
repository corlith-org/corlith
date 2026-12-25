/** A small designed page, and the props of the designer for it (unit tests and Playwright). */
import { TABLE } from "../design/compile/compile";
import type { DesignedComposition, DesignEditProps, OfferedPart } from "../types/design";

const text = (words: string) => [{ text: words }];

export const LOAF = "0190a000-0000-7000-8000-0000000000aa";

/** A small page with everything the table of section 7 needs. */
export const BAKERY: DesignedComposition = {
  parts: [
    {
      kind: "box",
      id: "hero",
      parts: [
        { kind: "heading", id: "h1", level: 2, text: text("Fresh bread, daily") },
        { kind: "paragraph", id: "p1", text: [{ text: "Baked " }, { text: "every morning", marks: ["strong"] }, { text: " in " }, { text: "our shop", link: "/shop" }, { text: "." }] },
        { kind: "button", id: "b1", text: "See the shop", link: { path: "/shop" } },
      ],
    },
    { kind: "columns", id: "cols", columns: [{ parts: [{ kind: "paragraph", id: "left", text: text("Open from seven.") }] }, { parts: [{ kind: "paragraph", id: "right", text: text("Closed on Mondays.") }] }] },
    {
      kind: "tabs",
      id: "tabs",
      label: "Prices",
      items: [
        { id: "t1", title: "Bread", parts: [{ kind: "paragraph", id: "tp1", text: text("Rye, four euros.") }] },
        { id: "t2", title: "Cakes", parts: [{ kind: "paragraph", id: "tp2", text: text("Apple, three euros.") }] },
      ],
    },
    { kind: "image", id: "pic", file: LOAF, alt: "A loaf" },
    { kind: "paragraph", id: "last", text: text("See you soon.") },
  ],
  design: {
    version: 1,
    parts: {
      hero: { name: "Opening", element: "section", styles: { self: { base: { padding: [{ length: 32000, unit: "px" }], background: [{ colour: { token: "surface" } }] }, at: { phone: { padding: [{ length: 8000, unit: "px" }] } } } } },
    },
  },
};

const offered = Object.keys(TABLE.kinds)
  .filter((kind) => kind !== "page" && kind !== "piece")
  .map((kind) => ({ kind }) as OfferedPart);

export function designProps(value: DesignedComposition = BAKERY, more: Partial<DesignEditProps> = {}): DesignEditProps {
  return {
    item: { entity_type: "content", subtype: "page", id: "0190a000-0000-7000-8000-000000000001", title: "The bakery", published: true, language: "en" },
    field: "body",
    revision_id: "0190a000-0000-7000-8000-0000000000b1",
    value,
    followed: null,
    working_copy: null,
    draft_saved_at: null,
    canvas: {
      app: "",
      files: { [LOAF]: { id: LOAF, filename: "loaf.png", mime: "image/png", size: 2048, width: 240, height: 120, visibility: "public", image: true, url: `/files/${LOAF}`, renditions: {}, created_at: "2026-12-01T09:00:00Z" } },
      sheets: ["/tokens.css", "/theme.css"],
      round: {
        layout: {
          canonical_url: "https://example.org/bakery",
          menus: {},
          breadcrumbs: [{ title: "Home", href: "/" }, { title: "The bakery", href: null }],
          meta: { title: "", description: "", noindex: false, og: { title: "", description: "", type: "website", url: "", site_name: "" } },
        },
        subtype: "Page",
        owner: null,
        created_at: "2026-12-01T09:00:00Z",
      },
      theme: {
        id: "sample",
        version: "1.0.0",
        preview: false,
        stylesheets: ["/theme.css"],
        tokens: "/tokens.css",
        classes: [],
        zones: ["header", "navigation", "footer"],
        arrangements: { home: "single", item: "single", term: "single", listing: "single", search: "single", error: "single", account: "single" },
        logo: null,
      },
    },
    site_styles: { version: 1, colours: [], fonts: [], type_styles: [], sizes: [], shared: [], elements: {}, devices: TABLE.devices },
    offered,
    text: { marks: { strong: true, emphasis: true, code: true }, links: { schemes: ["https"], relative: true } },
    prefs: {},
    defaults: {},
    may: { design: true, overlay: false, site_styles: false, starters: false },
    ...more,
  };
}
