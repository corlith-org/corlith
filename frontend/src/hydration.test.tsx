import type { Page } from "@inertiajs/core";
import { App } from "@inertiajs/react";
import { renderToString } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ANONYMOUS } from "./test/harness";
import { late } from "./components/parts/basic/late";
import { entity, listingDescription } from "./test/fixtures";
import { ENGLISH } from "./test/messages";
import { noted, writtenTag, type Written } from "./lib/written";

// The real Inertia client (the test setup stubs `usePage` and `<Head>` for page tests).
vi.unmock("@inertiajs/react");

const { appTree, boot, mount, pageTitle, resolvePage } = await import("./app");
const { layoutFor } = await import("./layouts");

const PAGE = {
  component: "Site/Home",
  props: {
    site: { name: "Acme" },
    auth: ANONYMOUS,
    menu: [],
    errors: {},
    items: { items: [entity({ title: "Hydrated story" })], total: 1, limit: 10, offset: 0 },
    urls: {},
    displays: {},
    markup: {},
    media: {},
  },
  url: "/",
  version: "v1",
  flash: {},
} as unknown as Page;

/** The document as the Rust server writes it for a server-rendered page. */
async function serverRenderedDocument(): Promise<HTMLElement> {
  return (await notedDocument()).drawn;
}

/** The same, and what the server wrote on it. */
async function notedDocument(shown = PAGE): Promise<{ drawn: HTMLElement; written: Written }> {
  const component = await resolvePage(shown.component);
  const { drawn: markup, written } = noted(() => renderToString(
    appTree(App as never, {
      initialPage: shown,
      initialComponent: component,
      resolveComponent: (name: string) => resolvePage(name),
      titleCallback: pageTitle,
      defaultLayout: layoutFor,
    }),
  ));
  const data = document.createElement("script");
  data.dataset.page = "app";
  data.type = "application/json";
  data.textContent = JSON.stringify(shown);
  const el = document.createElement("div");
  el.dataset.serverRendered = "true";
  el.id = "app";
  // Parsed exactly as the browser parses the server's document (the markup is our own).
  el.append(document.createRange().createContextualFragment(markup));
  document.body.replaceChildren(data, el);
  // The catalogue the server rendered with, named (and preloaded) by the head.
  const link = document.createElement("link");
  link.rel = "preload";
  link.setAttribute("href", "/interface/en/public.0123456789abcdef.json");
  link.setAttribute("data-messages", "");
  document.head.replaceChildren(link);
  vi.stubGlobal(
    "fetch",
    vi.fn(() => Promise.resolve(new Response(JSON.stringify(ENGLISH.data), { status: 200 }))),
  );
  return { drawn: el, written };
}

afterEach(() => {
  document.body.replaceChildren();
  document.head.replaceChildren();
  vi.unstubAllGlobals();
});

describe("hydration of server-rendered pages", () => {
  it("hydrates the server markup in place, without mismatches, then shows the reader's own time", async () => {
    const errors = vi.spyOn(console, "error");
    const el = await serverRenderedDocument();
    const heading = el.querySelector("h2");
    expect(el.querySelector("time")?.textContent).toMatch(/ UTC$/);

    await boot();

    // The same DOM nodes: hydrated, not replaced by a fresh render.
    await vi.waitFor(() => {
      expect(el.querySelector("time")?.textContent).not.toMatch(/ UTC$/);
    });
    expect(el.querySelector("h2")).toBe(heading);
    expect(heading?.textContent).toBe("Hydrated story");
    expect(errors).not.toHaveBeenCalled();
  });

  /** A listing's groups are fetched when a page has them: the server's page shows them all the same. */
  const described = listingDescription({ groups: { label: "Author", layout: "table", totals: [{ of: "count", label: null, date: false }], link: null, path: "/news" } });
  const groups = { items: [{ name: "Ada", value: "a1", totals: [2] }], more: false, withheld: false };
  const piece = { kind: "listing", id: "by-author", title: "By author", listing: described, groups, items: [], displays: {}, markup: {}, media: {}, urls: {}, more: false };
  const listingPage = { component: "Site/Listing", props: { ...PAGE.props, listing: described, parameter: null, chosen: { filters: {}, sort: null }, results: { items: [], page: 1, pages: 1, total: 0, more: false, groups } } };
  const pieceInAZone = { component: "Site/Home", props: { ...PAGE.props, theme: { zones: ["before_content"] }, layout: { canonical_url: "https://example.org/", menus: {}, breadcrumbs: [], meta: { title: "Acme", description: "", noindex: false, og: { title: "Acme", description: "", type: "website", url: "https://example.org/", site_name: "Acme" } }, zones: { before_content: [piece] } } } };

  it.each([listingPage, pieceInAZone])("hydrates $component with a listing's groups, whose code it fetches first", async (page) => {
    const groupParts = await import("./components/ListingGroups");
    const errors = vi.spyOn(console, "error");
    late.groups = groupParts;
    const { drawn: el } = await notedDocument({ ...PAGE, ...page });
    // What the server sends holds the groups.
    const table = el.querySelector("table.listing-groups");
    expect(table?.textContent).toContain("Ada");
    delete late.groups;

    await boot();

    await vi.waitFor(() => {
      expect(late.groups).toBe(groupParts);
    });
    await new Promise((done) => setTimeout(done, 100));
    // Taken over as it was: not emptied, not drawn again.
    expect(el.querySelector("table.listing-groups")).toBe(table);
    expect(errors).not.toHaveBeenCalled();
    errors.mockRestore();
  });

  it("keeps the time the server wrote where the site has a zone", async () => {
    const errors = vi.spyOn(console, "error");
    const site = { ...(PAGE.props.site as object), time_zone: "America/Denver" };
    const { drawn: el } = await notedDocument({ ...PAGE, props: { ...PAGE.props, site } });
    const time = el.querySelector("time")?.textContent;
    const heading = el.querySelector("h2");
    expect(time).not.toMatch(/ UTC$/);
    await boot();
    await vi.waitFor(() => {
      expect(el.querySelector("h2")).toBe(heading);
    });
    expect(el.querySelector("time")?.textContent).toBe(time);
    expect(errors).not.toHaveBeenCalled();
  });

  it("hydrates a page whose server writes dates in another way than the browser", async () => {
    const errors = vi.spyOn(console, "error");
    const { drawn: el, written } = await notedDocument();
    const time = el.querySelector("time");
    const heading = el.querySelector("h2");
    const own = time?.textContent ?? "";
    const theirs = own.replace(/, (?=\d+:)/, " at ");
    expect(theirs).not.toBe(own);
    if (time !== null) {
      time.textContent = theirs;
    }
    const tag = writtenTag(JSON.parse(JSON.stringify(written).replaceAll(own.replace(" UTC", ""), theirs.replace(" UTC", ""))) as typeof written);
    document.head.append(document.createRange().createContextualFragment(tag ?? ""));

    await boot();

    await vi.waitFor(() => {
      expect(el.querySelector("time")?.textContent).not.toMatch(/ UTC$/);
    });
    expect(el.querySelector("h2")).toBe(heading);
    expect(errors).not.toHaveBeenCalled();
  });

  it("renders from scratch when the page was not rendered on the server", () => {
    const el = document.createElement("div");
    const stale = document.createElement("p");
    el.append(stale);
    document.body.append(el);
    mount(el, <span>fresh</span>);
    return vi.waitFor(() => {
      expect(el.textContent).toBe("fresh");
      expect(stale.isConnected).toBe(false);
    });
  });
});
