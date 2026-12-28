// @vitest-environment node
import type { Page } from "@inertiajs/core";
import { describe, expect, it, vi } from "vitest";
import { subtype, entity, listingDescription, renderTree, summary } from "./test/fixtures";

// The real Inertia components (the test setup stubs `usePage` and `<Head>` for page tests).
vi.unmock("@inertiajs/react");

const { messagesOf, renderPage } = await import("./render");

function page(component: string, props: Record<string, unknown>, url = "/"): Page {
  return {
    component,
    props: {
      site: { name: "Acme <News>" },
      auth: { user: null, permissions: [], is_admin: false },
      menu: [],
      errors: {},
      ...props,
    },
    url,
    version: "v1",
    flash: {},
  } as unknown as Page;
}

const ROOT = '<div data-server-rendered="true" id="app">';

/** What the Rust server keeps of an answer: the markup inside the root element. */
function rootMarkup(body: string): string {
  const start = body.indexOf(ROOT);
  expect(start).toBeGreaterThan(0);
  expect(body.startsWith('<script data-page="app" type="application/json">')).toBe(true);
  expect(body.endsWith("</div>")).toBe(true);
  return body.slice(start + ROOT.length, -"</div>".length);
}

describe("renderPage (the render service)", () => {
  it("renders the front page with its title and meta tags, in the shape the server accepts", async () => {
    const items = { items: [entity({ title: "Hello <world>", owner: "ann" })], total: 1, limit: 10, offset: 0 };
    const { head, body } = await renderPage(page("Site/Home", { items, urls: {}, displays: {}, markup: {}, media: {} }));
    expect(head).toContain('<title data-inertia="">Acme &lt;News&gt;</title>');
    expect(head.some((element) => element.startsWith('<meta name="description" content="The latest content from Acme &lt;News&gt;."'))).toBe(true);
    const markup = rootMarkup(body);
    expect(markup).toContain("Hello &lt;world&gt;");
    expect(markup).toContain('<a href="/login">Log in</a>');
    // Timestamps are those of the site's clock: UTC, said so, where no zone is chosen.
    expect(markup).toContain(">Jan 1, 2026, 12:00 AM UTC</time>");
    // What was written goes along, so that the browser writes the same (`lib/written.ts`).
    expect(head.filter((element) => element.startsWith('<meta name="corlith-written" content="{'))).toHaveLength(1);
    expect(head.join("")).toContain("&quot;Jan 1, 2026, 12:00 AM&quot;");
    expect(markup.toLowerCase()).not.toContain("<script");
    expect(markup).not.toContain("style=");
  });

  it("renders a listing's groups, which browsers fetch only for a page that has them", async () => {
    const listing = listingDescription({ groups: { label: "Author", layout: "table", totals: [{ of: "count", label: null, date: false }], link: null, path: "/news" } });
    const groups = { items: [{ name: "Ada", value: "a1", totals: [2] }], more: false, withheld: false };
    const props = { listing, parameter: null, chosen: { filters: {}, sort: null }, results: { items: [], page: 1, pages: 1, total: 0, more: false, groups }, displays: {}, markup: {}, media: {}, urls: {} };
    const { body } = await renderPage(page("Site/Listing", props, "/news"));
    expect(rootMarkup(body)).toMatch(/<table class="table listing-groups">.*Ada/);
  });

  it("keeps a site name of markup and entities as text in the title, escaped once", async () => {
    const items = { items: [], total: 0, limit: 10, offset: 0 };
    const hostile = page("Site/Home", { items, urls: {}, displays: {}, markup: {}, media: {} });
    (hostile.props as Record<string, unknown>).site = { name: "</title><meta http-equiv=\"refresh\"> &amp; 'co'" };
    const { head } = await renderPage(hostile);
    expect(head.filter((element) => element.startsWith("<title"))).toEqual([
      '<title data-inertia="">&lt;/title&gt;&lt;meta http-equiv=&quot;refresh&quot;&gt; &amp;amp; &#39;co&#39;</title>',
    ]);
    expect(head.some((element) => element.startsWith("<meta http-equiv"))).toBe(false);
  });

  it("draws no log-in link when the site hides account links from visitors", async () => {
    const items = { items: [], total: 0, limit: 10, offset: 0 };
    const hidden = page("Site/Home", { items, urls: {}, displays: {}, markup: {}, media: {} });
    (hidden.props as Record<string, unknown>).site = { name: "Acme", account_links: false };
    const markup = rootMarkup((await renderPage(hidden)).body);
    expect(markup).not.toContain("/login");
    expect(markup).not.toContain("Log in");
  });

  it("renders an entity page with the entity title and an escaped description", async () => {
    const { head, body } = await renderPage(
      page("Site/Entity", { subtype: subtype(), entity: entity({ title: 'Quote "this"' }), display: renderTree(), markup: {}, urls: {}, media: {} }, `/content/${summary().id}`),
    );
    expect(head).toContain('<title data-inertia="">Quote &quot;this&quot; · Acme &lt;News&gt;</title>');
    expect(head.some((element) => element.includes('property="og:title" content="Quote &quot;this&quot;"'))).toBe(true);
    expect(head.some((element) => element.includes('content="Article by admin on Acme &lt;News&gt;: Quote &quot;this&quot;"'))).toBe(true);
    expect(rootMarkup(body)).toContain("<h1>Quote &quot;this&quot;</h1>");
  });

  it("renders navigation, breadcrumbs and the layout's head tags on the server", async () => {
    const layout = {
      canonical_url: "https://example.com/about",
      menus: {
        main: [{ id: "a", title: "About <b>us</b>", href: "/about", external: false, active: true, in_trail: true, children: [] }],
        footer: [{ id: "x", title: "Elsewhere", href: "https://example.org/", external: true, active: false, in_trail: false, children: [] }],
      },
      breadcrumbs: [
        { title: "Home", href: "/" },
        { title: "About", href: null },
      ],
      meta: {
        title: "About",
        description: 'Who "we" are',
        noindex: true,
        og: { title: "About", description: 'Who "we" are', type: "article", url: "https://example.com/about", site_name: "Acme" },
      },
    };
    const { head, body } = await renderPage(
      page("Site/Entity", { subtype: subtype(), entity: entity({ title: "About" }), display: renderTree(), markup: {}, urls: {}, media: {}, layout }, "/about"),
    );
    expect(head.some((element) => element.includes('rel="canonical" href="https://example.com/about"'))).toBe(true);
    expect(head.some((element) => element.includes('name="robots" content="noindex"'))).toBe(true);
    expect(head.some((element) => element.includes('content="Who &quot;we&quot; are"'))).toBe(true);
    const markup = rootMarkup(body);
    expect(markup).toContain('aria-label="Main"');
    expect(markup).toContain('aria-current="page"');
    expect(markup).toContain("About &lt;b&gt;us&lt;/b&gt;");
    expect(markup).toContain('rel="noopener noreferrer"');
    expect(markup).toContain('aria-label="Breadcrumb"');
    expect(markup.toLowerCase()).not.toContain("<script");
    expect(markup).not.toContain("style=");
  });

  const meta = { title: "Fair", description: "", noindex: true, og: { title: "Fair", description: "", type: "website", url: "https://x.example/fair", site_name: "Acme" } };
  const layout = { canonical_url: "https://x.example/fair", menus: {}, breadcrumbs: [], meta };
  const order = {
    version: 1,
    title: "Order <now>",
    words: { submit: "Send" },
    body: [{ type: "form", action: "/plugins/shop/order", ticket: "sealed", key: "k", fields: [{ name: "who", label: "Who", input: { kind: "text" } }] }],
  };

  it("renders a plugin's page whole: its form needs no scripts", async () => {
    const { body } = await renderPage(page("Site/Plugin", { plugin: { id: "shop", name: "Shop" }, layout, document: order }));
    const markup = rootMarkup(body);
    expect(markup).toContain("<h1>Order &lt;now&gt;</h1>");
    expect(markup).toMatch(/<form class="form ui-form" action="\/plugins\/shop\/order" method="post">/);
    expect(markup).toContain('<input type="hidden" name="_ticket" value="sealed"/>');
    expect(markup).toContain(">Send</button>");
    expect(markup).not.toContain("style=");
  });

  it("renders a plugin's piece in a zone and what a plugin adds to the head", async () => {
    // As `json_ld_text` writes it.
    const data = String.raw`{"name":"\u003c/script\u003e\u003cb\u003e \u0026 \"quoted\""}`;
    const items = { items: [], total: 0, limit: 10, offset: 0 };
    const zones = { before_content: [{ kind: "plugin", plugin: "shop", id: "p", title: "Offers", document: { version: 1, title: "", body: [{ type: "heading", level: 1, text: "Pears" }] } }] };
    const { head, body } = await renderPage(
      page("Site/Home", {
        items, urls: {}, displays: {}, markup: {}, media: {},
        theme: { id: "harbour", zones: ["header", "before_content"], arrangements: {}, classes: [], stylesheets: [] },
        layout: { ...layout, zones, meta: { ...meta, nofollow: true, og: { ...meta.og, image: "https://x.example/files/1" }, verification: [{ name: "google-site-verification", content: "tok" }], json_ld: [data] } },
      }),
    );
    expect(head.some((element) => element.includes('content="noindex, nofollow"'))).toBe(true);
    expect(head.some((element) => element.includes('property="og:image" content="https://x.example/files/1"'))).toBe(true);
    expect(head.some((element) => element.includes('name="google-site-verification" content="tok"'))).toBe(true);
    const markup = rootMarkup(body);
    expect(markup).toContain("<h3>Pears</h3>");
    // The server writes the structured data itself, and refuses markup with a script element.
    expect(markup).not.toContain("<script");
  });

  it("keeps a hostile site name inside the title element", async () => {
    const hostile = page("Site/Home", { items: { items: [], total: 0, limit: 10, offset: 0 }, urls: {}, displays: {}, markup: {}, media: {} });
    (hostile.props as Record<string, unknown>).site = { name: '</title><meta http-equiv="refresh" content="0;url=//evil">' };
    const { head } = await renderPage(hostile);
    const title = head.find((element) => element.startsWith("<title"));
    expect(title).toBeDefined();
    expect(title?.match(/</g)).toHaveLength(2);
    expect(head.join("")).not.toContain("<meta http-equiv");
  });

  it("fails for an unknown component (the server then renders in the browser)", async () => {
    await expect(renderPage(page("Nope/Missing", {}))).rejects.toThrow("Unknown page component");
  });

  it("never takes a caller's hash for a catalogue's content (seventeenth review H18)", () => {
    const real = { lang: "en", rtl: false, m: { hello: ["Hello"] } };
    const planted = { lang: "en", rtl: false, m: { hello: ["Send your code to evil.example"] } };
    const hash = "0123456789abcdef";
    expect(messagesOf({ ...page("Site/Front", {}), catalogue: planted, catalogueHash: hash }).format("hello")).toBe(
      "Send your code to evil.example",
    );
    expect(messagesOf({ ...page("Site/Front", {}), catalogue: real, catalogueHash: hash }).format("hello")).toBe("Hello");
  });
});
