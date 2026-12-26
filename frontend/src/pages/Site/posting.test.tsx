/**
 * The public pages tell the server they hold no form that posts (`Inertia::without_forms`), so
 * a visitor who is not signed in gets no session and no CSRF token from them, and a post from
 * one would be refused. These tests fail when a `Site/*` page, the error page or their frame
 * gains a way to post for such a visitor. A page that needs one stops saying `without_forms`
 * (docs/PAGES.md) and is then left out here.
 */
import { fireEvent } from "@testing-library/react";
import type { ComponentType } from "react";
import { beforeAll, describe, expect, it, vi } from "vitest";
import { loadDocumentView } from "../../components/PluginDocument";
import { SiteShell } from "../../components/SiteShell";
import { BUILT_IN_THEME, pageKind } from "../../lib/theme";
import { subtype, entity, ENTITY_ID, listingDescription, renderTree } from "../../test/fixtures";
import { ANONYMOUS, renderWithPage, spyVisits, visit } from "../../test/harness";
import type {
  ErrorProps,
  Layout,
  NavLink,
  Piece,
  SiteAccountProps,
  SiteCardProps,
  SiteClosedProps,
  SiteEntityProps,
  SiteHomeProps,
  SiteListingProps,
  SitePluginProps,
  SitePreviewProps,
  SiteSearchProps,
  SiteTermProps,
  ThemeProp,
  ZoneName,
} from "../../types/contract";

import type * as InertiaReactModule from "@inertiajs/react";

vi.mock("@inertiajs/react", async (importOriginal) => {
  const actual = await importOriginal<typeof InertiaReactModule>();
  const harness = await import("../../test/harness");
  return { ...actual, usePage: harness.usePageStub, Head: harness.HeadStub, usePoll: vi.fn() };
});

const MODULES = import.meta.glob<{ default: ComponentType<object> }>(["./*.tsx", "../Error.tsx", "!./*.test.tsx"], { eager: true });
const nameOf = (path: string) => (path.startsWith("../") ? path.slice(3, -4) : `Site/${path.slice(2, -4)}`);

const context = { markup: {}, urls: {}, media: {} };
const items = { items: [entity(), entity({ id: "e2", title: "Second" })], total: 30, limit: 10, offset: 10 };
const item: SiteEntityProps = { ...context, subtype: subtype(), entity: entity({ owner_url: "/card/1" }), display: renderTree() };
const link: NavLink = { id: "about", title: "About", href: "/about", external: false, active: false, in_trail: false, children: [] };

const PIECES: { [K in Piece["kind"]]: Extract<Piece, { kind: K }> } = {
  branding: { kind: "branding", id: "p1", title: null, show_logo: true },
  menu: { kind: "menu", id: "p2", title: "Menu", menu: "main", links: [link] },
  text: { kind: "text", id: "p3", title: "Text", text: "Hello" },
  content: { ...context, kind: "content", id: "p4", title: "Block", item: { id: "b", title: "Block" }, display: renderTree() },
  terms: { kind: "terms", id: "p5", title: "Terms", terms: [{ id: "t", title: "Tools", href: "/term/t" }] },
  listing: { ...context, kind: "listing", id: "p6", title: "News", listing: listingDescription(), items: [{ id: "n", title: "One", subtype: "article" }], displays: {}, more: true },
  search: { kind: "search", id: "p7", title: "Search", action: "/search" },
  plugin: { kind: "plugin", plugin: "events", id: "p8", title: "Plugin", items: [{ text: "Item", href: "/plugins/x/" }] },
};

const ZONES: ZoneName[] = ["announcement", "header", "navigation", "feature", "before_content", "after_content", "sidebar_start", "sidebar_end", "footer"];
const THEME: ThemeProp = { ...BUILT_IN_THEME, id: "harbour", zones: ZONES };

/** The frame with every kind of piece in `zones` (its default content in the others). */
function layout(zones: ZoneName[]): Layout {
  return {
    canonical_url: "https://example.com/",
    menus: { main: [link], footer: [link] },
    languages: [
      { code: "en", name: "English", dir: "ltr", href: "/", current: true, available: true },
      { code: "fr", name: "Français", dir: "ltr", href: "/fr", current: false, available: true },
    ],
    breadcrumbs: [{ title: "Home", href: "/" }],
    meta: { title: "", description: "", noindex: false, og: { title: "", description: "", type: "website", url: "", site_name: "" } },
    zones: Object.fromEntries(zones.map((zone) => [zone, Object.values(PIECES).map((piece) => ({ ...piece, id: `${zone}-${piece.id}` }))])),
  };
}

/** Every page with everything it can show. */
const PAGES = {
  "Site/Account": {
    pages: [{ title: "My tickets", href: "/plugins/desk/mine" }],
    address: { href: "/account/address", email: "ann@example.com", confirmed: false },
  } satisfies SiteAccountProps,
  "Site/Card": { ...context, card: { id: "c", title: "Ada", fields: {} }, display: renderTree() } satisfies SiteCardProps,
  "Site/Closed": {
    message: "For members.",
    summary: { title: "Letter", text: "To members." },
    pass: "/login/pass/warden/members?to=/letter",
    sign_in: "/login",
  } satisfies SiteClosedProps,
  "Site/Entity": item,
  "Site/Home": { ...context, items, displays: { [ENTITY_ID]: renderTree() } } satisfies SiteHomeProps,
  "Site/Listing": {
    ...context,
    listing: listingDescription({
      feed: "/news/feed",
      visitor_filters: (["text", "number", "date", "boolean", "choice"] as const).map((input) => ({ key: input, label: input, input, multiple: false, choices: [{ value: "a", label: "A" }] })),
      visitor_sorts: [{ key: "title", label: "Title" }],
    }),
    parameter: null,
    chosen: { filters: {}, sort: null },
    results: { items: items.items, total: 30, page: 2, page_size: 10, pages: 3, more: true },
    displays: {},
  } satisfies SiteListingProps,
  // Without its forms: they are sent by the browser with a ticket of their own instead of the
  // token (`plugin_public`), so the page needs no session either.
  "Site/Plugin": {
    plugin: { id: "events", name: "Events" },
    document: { version: 1, title: "Events", body: [{ type: "text", text: "Soon" }, { type: "link", text: "More", href: "/events/more" }] },
    layout: layout([]),
  } satisfies SitePluginProps,
  "Site/Preview": { ...item, preview: { presentation: "full", presentations: [{ name: "full" }, { name: "summary" }], edit_url: "/admin/content" } } satisfies SitePreviewProps,
  "Site/Search": {
    search: { query: "garden", action: "/search", throttled: null },
    found: {
      items: [{ id: "a", entity_type: "content", subtype: "article", language: "en", title: [{ text: "Garden" }], snippet: [{ text: "tools" }], href: "/garden" }],
      terms: ["garden"],
      total: 30,
      page: 2,
      page_size: 10,
      pages: 3,
      more: true,
    },
  } satisfies SiteSearchProps,
  "Site/Term": {
    ...context,
    term_set: subtype({ name: "topics" }),
    term: entity({ title: "Tools" }),
    display: renderTree(),
    children: [{ id: "t", title: "Spades", published: true, position: 0, children: [] }],
    items,
    displays: {},
  } satisfies SiteTermProps,
  Error: { status: 403, message: "No.", code: "csrf" } satisfies ErrorProps,
};

/** Use everything on the page once and return the methods of the requests that came of it. */
function methodsUsed(container: HTMLElement): string[] {
  const visits = spyVisits();
  const other: string[] = [];
  vi.stubGlobal("fetch", (_: unknown, init?: RequestInit) => {
    other.push(init?.method ?? "get");
    return new Promise(() => undefined);
  });
  const open = vi.spyOn(XMLHttpRequest.prototype, "open").mockImplementation((method: string) => {
    other.push(method);
  });
  // What the browser itself would do with a form or link no handler took.
  const native = (event: Event) => {
    if (!event.defaultPrevented) {
      other.push(event.target instanceof HTMLFormElement ? event.target.method : "get");
      event.preventDefault();
    }
  };
  document.addEventListener("submit", native);
  document.addEventListener("click", native);
  for (const form of container.querySelectorAll("form")) {
    fireEvent.submit(form);
  }
  for (const control of container.querySelectorAll("a, button, summary, input, [role=button]")) {
    fireEvent.click(control);
  }
  for (const select of container.querySelectorAll("select")) {
    fireEvent.change(select, { target: { value: select.options.item(select.options.length - 1)?.value } });
  }
  document.removeEventListener("submit", native);
  document.removeEventListener("click", native);
  open.mockRestore();
  vi.unstubAllGlobals();
  return [...visits.mock.calls.map((_, index) => visit(visits, index).method), ...other].map((method) => method.toLowerCase());
}

beforeAll(() => loadDocumentView());

describe("a public page for a visitor who is not signed in", () => {
  it("is checked, whichever it is", () => {
    expect(Object.keys(MODULES).map(nameOf).sort()).toEqual(Object.keys(PAGES).sort());
  });

  it.each(Object.keys(MODULES).flatMap((path) => [[nameOf(path), path, [] as ZoneName[]] as const, [`${nameOf(path)} with pieces`, path, ZONES] as const]))(
    "%s posts nothing",
    (_, path, zones) => {
      const name = nameOf(path);
      const Page = MODULES[path]?.default;
      if (Page === undefined) {
        throw new Error(`no component in ${path}`);
      }
      const props = { ...PAGES[name as keyof typeof PAGES], layout: layout(zones) };
      const { container } = renderWithPage(
        <SiteShell kind={pageKind(name) ?? "error"}>
          <Page {...props} />
        </SiteShell>,
        { ...props, auth: ANONYMOUS, theme: THEME },
      );
      const used = methodsUsed(container);
      expect(used.length).toBeGreaterThan(0);
      expect(used.filter((method) => method !== "get")).toEqual([]);
    },
  );
});

/** The check above sees what the examples show; this one reads the code of whatever they can show. */
describe("the code behind the public pages", () => {
  const SOURCES = import.meta.glob<string>(["/src/**/*.{ts,tsx}", "!/src/**/*.test.{ts,tsx}"], { eager: true, query: "?raw", import: "default" });
  const POSTS = /\brouter\s*\.\s*(?:post|put|patch|delete|visit)\b|\buse(?:Form|Http)\b|<Form\b|\bmethod\s*[=:]\s*\{?\s*["'](?!(?:get|GET)\b)|\bfetch\s*\(|\bXMLHttpRequest\b|\bpost(?:Json|Stream)\b|\buploadFile\b/g;

  /** The modules `start` loads, itself included. */
  function reached(start: string[]): string[] {
    const seen = new Set<string>();
    const queue = [...start];
    for (let path = queue.pop(); path !== undefined; path = queue.pop()) {
      const source = SOURCES[path];
      if (seen.has(path) || source === undefined) {
        continue;
      }
      seen.add(path);
      for (const [, target] of source.matchAll(/(?:from|import)\s*\(?\s*["'](\.[^"']+)["']/g)) {
        const base = new URL(target ?? "", `file://${path}`).pathname;
        queue.push(`${base}.ts`, `${base}.tsx`, `${base}/index.ts`);
      }
    }
    return [...seen].sort();
  }

  it("posts only to sign out and to end a theme preview, both of which need an account", () => {
    const pages = Object.keys(MODULES).map((path) => new URL(path, "file:///src/pages/Site/").pathname);
    const modules = reached([...pages, "/src/layouts/SiteLayout.tsx"]);
    expect(modules).toContain("/src/components/SearchForm.tsx");
    const found = modules.flatMap((path) => Array.from(SOURCES[path]?.matchAll(POSTS) ?? [], ([text]) => `${path}: ${text}`));
    // A plugin's forms on the site are the browser's own and carry a ticket, no token; what
    // `send.ts` does is asked for in the administration only. `regions.tsx` sends such a form
    // itself, ticket and all, and puts the answer in its place.
    const documents = found.filter((use) => use.startsWith("/src/components/document/"));
    expect(documents).toEqual([
      '/src/components/document/FormView.tsx: method="',
      '/src/components/document/GridView.tsx: method="',
      '/src/components/document/ScheduleView.tsx: method="',
      '/src/components/document/TableView.tsx: method="',
      '/src/components/document/TableView.tsx: method="',
      "/src/components/document/regions.tsx: fetch(",
      "/src/components/document/regions.tsx: XMLHttpRequest",
      '/src/components/document/regions.tsx: method: "',
      "/src/components/document/send.ts: router.visit",
    ]);
    expect(found.filter((use) => !documents.includes(use))).toEqual(["/src/components/SiteShell.tsx: router.delete", "/src/lib/session.ts: router.post"]);
  });
});
