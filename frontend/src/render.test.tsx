// @vitest-environment node
import type { Page } from "@inertiajs/core";
import { describe, expect, it, vi } from "vitest";
import { subtype, entity, renderTree, summary } from "./test/fixtures";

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
    expect(head).toContain('<title data-inertia="">Acme &#60;News&#62;</title>');
    expect(head.some((element) => element.startsWith('<meta name="description" content="The latest content from Acme &lt;News&gt;."'))).toBe(true);
    const markup = rootMarkup(body);
    expect(markup).toContain("Hello &lt;world&gt;");
    expect(markup).toContain('<a href="/login">Log in</a>');
    // Timestamps are rendered in UTC on the server; the browser switches to local time.
    expect(markup).toContain(">Jan 1, 2026, 12:00 AM UTC</time>");
    expect(markup.toLowerCase()).not.toContain("<script");
    expect(markup).not.toContain("style=");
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
    expect(head).toContain('<title data-inertia="">Quote &quot;this&quot; · Acme &#60;News&#62;</title>');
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
