import type { Page } from "@inertiajs/core";
import { App } from "@inertiajs/react";
import { renderToString } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ANONYMOUS } from "./test/harness";
import { entity } from "./test/fixtures";
import { ENGLISH } from "./test/messages";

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
  const component = await resolvePage(PAGE.component);
  const markup = renderToString(
    appTree(App as never, {
      initialPage: PAGE,
      initialComponent: component,
      resolveComponent: (name: string) => resolvePage(name),
      titleCallback: pageTitle,
      defaultLayout: layoutFor,
    }),
  );
  const data = document.createElement("script");
  data.dataset.page = "app";
  data.type = "application/json";
  data.textContent = JSON.stringify(PAGE);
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
  return el;
}

afterEach(() => {
  document.body.replaceChildren();
  document.head.replaceChildren();
  vi.unstubAllGlobals();
});

describe("hydration of server-rendered pages", () => {
  it("hydrates the server markup in place, without mismatches, then shows local time", async () => {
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
