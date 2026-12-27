/** What a site would send the designer, for the demo's one page. */
import type { SharedProps } from "../../types/contract";
import type { DesignedComposition, DesignEditProps, OfferedPart } from "../../types/design";
import { TABLE } from "../compile/compile";
import { FILES } from "./files";
import { SAMPLE_TITLE } from "./sample";

export const ITEM: DesignEditProps["item"] = { entity_type: "content", subtype: "page", id: "0190a000-0000-7000-8000-0000000000d0", title: SAMPLE_TITLE, published: false, language: "en" };
const MADE_AT = "2026-12-01T09:00:00Z";

/** Parts that show what a site holds, its files or somebody else's pages. */
const NEED_A_SITE = new Set(["page", "listing", "menu", "terms", "search", "trail", "site", "item", "piece", "file", "embed", "video", "audio", "map"]);
export const OFFERED: OfferedPart[] = Object.keys(TABLE.kinds)
  .filter((kind) => !NEED_A_SITE.has(kind))
  .map((kind) => ({ kind }) as OfferedPart);

/** `sheets`: the theme's, tokens first. */
export function demoProps(value: DesignedComposition, sheets: { tokens: string; theme: string }, address: string): DesignEditProps {
  return {
    item: ITEM,
    field: "body",
    revision_id: "0190a000-0000-7000-8000-0000000000d1",
    value,
    followed: null,
    working_copy: null,
    draft_saved_at: null,
    canvas: {
      // As a site does it: Corlith's own sheet is the one this page links itself.
      app: "",
      sheets: [sheets.tokens, sheets.theme],
      files: FILES,
      theme: {
        id: "harbour",
        version: "1.0.0",
        preview: false,
        stylesheets: [sheets.theme],
        tokens: sheets.tokens,
        classes: ["theme-banded_header", "theme-density-comfortable"],
        zones: ["header", "navigation", "footer"],
        arrangements: { home: "single", item: "single", term: "single", listing: "single", search: "single", error: "single", account: "single" },
        logo: null,
      },
      round: {
        layout: {
          canonical_url: address,
          menus: {},
          breadcrumbs: [],
          meta: { title: "", description: "", noindex: true, og: { title: "", description: "", type: "website", url: "", site_name: "" } },
        },
        subtype: "Page",
        owner: null,
        created_at: MADE_AT,
      },
    },
    site_styles: { version: 1, colours: [], fonts: [], type_styles: [], sizes: [], shared: [], elements: {}, devices: TABLE.devices },
    offered: OFFERED,
    text: { marks: { strong: true, emphasis: true, code: true, underline: true, strike: true }, links: { schemes: ["https", "http", "mailto", "tel"], relative: true } } as DesignEditProps["text"],
    prefs: {},
    defaults: {},
    may: { design: true, overlay: false, site_styles: false, starters: false },
  };
}

/** What every page of a site has: here a site without a name, and nobody signed in. */
export const SHARED = {
  site: { name: "Corlith" },
  auth: { user: null, roles: [], permissions: [], is_admin: false },
  menu: [],
  errors: {},
  language: { code: "en", dir: "ltr", default: "en", enabled: [{ code: "en", name: "English", dir: "ltr" }] },
} as unknown as SharedProps;
