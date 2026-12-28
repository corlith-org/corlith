/**
 * Automated accessibility checks of the default theme's pages, as far as a DOM without layout
 * allows (axe-core on jsdom): landmarks, the skip link, heading order, names and roles of every
 * control and link, lists, ARIA. Colour contrast needs layout and is checked twice elsewhere:
 * every text pair of the theme's tokens is held to WCAG AA by the server (and the default theme's
 * pairs are asserted below), and `e2e/themes.spec.ts` runs axe with contrast in a browser.
 */
import axe from "axe-core";
import type { ReactElement } from "react";
import { describe, expect, it } from "vitest";
import { SiteLayout } from "./layouts/SiteLayout";
import { AuthLayout } from "./layouts/AuthLayout";
import { contrast } from "./lib/theme";
import ErrorPage from "./pages/Error";
import { AdminLayout } from "./layouts/AdminLayout";
import AccountSecurity from "./pages/Admin/Account/Security";
import Login from "./pages/Auth/Login";
import TwoStep from "./pages/Auth/TwoStep";
import TwoStepCodes from "./pages/Auth/TwoStepCodes";
import TwoStepSetup from "./pages/Auth/TwoStepSetup";
import OwnSecurity from "./pages/Auth/Security";
import SiteEntity from "./pages/Site/Entity";
import SiteListing from "./pages/Site/Listing";
import SiteSearch from "./pages/Site/Search";
import Home from "./pages/Site/Home";
import { subtype, enrolment, entity, listingDescription, renderTree } from "./test/fixtures";
import { ADMIN, ANONYMOUS, renderWithPage } from "./test/harness";
import type { Layout, ThemeProp } from "./types/contract";

/** The default theme (`themes/harbour`) as the server sends it, with pieces in several zones. */
const HARBOUR: ThemeProp = {
  id: "harbour",
  version: "1.0.0",
  preview: false,
  stylesheets: ["/theme-assets/harbour/0123456789abcdef/theme.css"],
  tokens: "/theme-tokens/harbour/0123456789abcdef.css",
  classes: ["theme-banded_header", "theme-density-comfortable"],
  zones: ["announcement", "header", "navigation", "feature", "before_content", "after_content", "sidebar_end", "footer"],
  arrangements: { home: "single", item: "sidebar_end", term: "sidebar_end", listing: "sidebar_end", search: "single", error: "single", account: "single" },
  logo: { url: "/files/logo", width: 40, height: 40 },
};

const link = (id: string, title: string) => ({ id, title, href: `/${id}`, external: false, active: id === "about", in_trail: id === "about", children: [] });

const LAYOUT: Layout = {
  canonical_url: "https://example.org/",
  menus: { main: [link("about", "About"), link("news", "News")], footer: [link("privacy", "Privacy")] },
  breadcrumbs: [
    { title: "Home", href: "/" },
    { title: "Hello world", href: null },
  ],
  meta: { title: "", description: "", noindex: false, og: { title: "", description: "", type: "website", url: "", site_name: "Test Site" } },
  zones: {
    announcement: [{ kind: "text", id: "notice", title: null, text: "Closed on Monday." }],
    feature: [{ kind: "text", id: "welcome", title: "Welcome", text: "Hello." }],
    sidebar_end: [
      { kind: "text", id: "hours", title: "Opening hours", text: "9 to 5." },
      { kind: "terms", id: "topics", title: "Topics", terms: [{ id: "t1", title: "Boats", href: "/term/t1" }] },
    ],
    footer: [{ kind: "menu", id: "legal", title: "Legal", menu: "footer", links: [link("privacy", "Privacy")] }],
  },
};

async function violations(ui: ReactElement, props: Record<string, unknown>): Promise<string[]> {
  const { container } = renderWithPage(ui, { auth: ANONYMOUS, theme: HARBOUR, ...props });
  document.documentElement.lang = "en";
  const results = await axe.run(container, {
    runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa", "best-practice"] },
    // Needs layout (computed colours, sizes): measured on the tokens below and in the browser suite.
    rules: { "color-contrast": { enabled: false }, "target-size": { enabled: false } },
  });
  return results.violations.map((violation) => `${violation.id}: ${violation.help} (${String(violation.nodes.length)})`);
}

describe("the default theme's pages have no automated accessibility violations", () => {
  it("home", async () => {
    const items = { items: [entity()], total: 1, limit: 10, offset: 0 };
    const props = { items, displays: {}, markup: {}, media: {}, urls: {}, layout: LAYOUT };
    expect(await violations(<SiteLayout><Home {...props} /></SiteLayout>, props)).toEqual([]);
  });

  it("an item, with its sidebar", async () => {
    const props = { subtype: subtype(), entity: entity(), display: renderTree(), markup: {}, media: {}, urls: {}, layout: { ...LAYOUT } };
    const arranged = { ...HARBOUR, arrangements: { ...HARBOUR.arrangements, error: "sidebar_end" as const } };
    expect(
      await violations(
        <SiteLayout>
          <SiteEntity {...props} />
        </SiteLayout>,
        { ...props, theme: arranged }),
    ).toEqual([]);
  });

  it("the sign-in page", async () => {
    const props = { accounts: { registration: true, password_reset: true }, to: null };
    expect(await violations(<AuthLayout><Login {...props} /></AuthLayout>, props)).toEqual([]);
  });

  it("the second step of signing in", async () => {
    expect(await violations(<AuthLayout><TwoStep /></AuthLayout>, {})).toEqual([]);
  });

  it("setting up the second step at sign-in", async () => {
    const setup = { stage: "setup" as const, mailed: true, enrolment: enrolment() };
    expect(await violations(<AuthLayout><TwoStepSetup {...setup} /></AuthLayout>, setup)).toEqual([]);
  });

  it("the enrolment code asked for before the second step is set up", async () => {
    const proof = { stage: "proof" as const, mailed: false, enrolment: null };
    expect(await violations(<AuthLayout><TwoStepSetup {...proof} /></AuthLayout>, proof)).toEqual([]);
  });

  it("the recovery codes shown after setting up", async () => {
    const codes = { recovery_codes: ["AAAA-BBBB-CCCC-DDDD", "EEEE-FFFF-GGGG-HHHH"], continue_url: "/admin" };
    expect(await violations(<AuthLayout><TwoStepCodes {...codes} /></AuthLayout>, codes)).toEqual([]);
  });

  it("the sign-in security page, with an authenticator being set up and new codes", async () => {
    const props = {
      two_step: { enrolled: true, enrolled_at: "2026-03-01T10:00:00Z", recovery_codes_left: 7, required: true, setup_in_progress: true },
      enrolment: enrolment(),
      recovery_codes: ["AAAA-BBBB-CCCC-DDDD"],
      address: { href: "/account/address", email: "ann@example.com", confirmed: false },
      sessions: { here: { signed_in_at: null }, others: [{ key: "k1", signed_in_at: null, expires_at: "2026-03-01T12:00:00Z" }], complete: false },
      preview_links: {
        links: ["a", "b"].map((id) => ({ id, title: "Plans", by_token: false, made_at: "2026-03-01T10:00:00Z", until: "2026-03-08T10:00:00Z", first_opened_at: null })),
        complete: false,
      },
    };
    expect(await violations(<AdminLayout><AccountSecurity {...props} /></AdminLayout>, { ...props, auth: ADMIN })).toEqual([]);
  });

  it("the sign-in security page of the site, with an authenticator being set up and new codes", async () => {
    const props = {
      two_step: { enrolled: true, enrolled_at: "2026-03-01T10:00:00Z", recovery_codes_left: 7, required: true, setup_in_progress: true },
      enrolment: enrolment(),
      recovery_codes: ["AAAA-BBBB-CCCC-DDDD"],
      address: { href: "/account/address", email: "ann@example.com", confirmed: false },
      sessions: { here: { signed_in_at: null }, others: [{ key: "k1", signed_in_at: null, expires_at: "2026-03-01T12:00:00Z" }], complete: false },
      preview_links: {
        links: ["a", "b"].map((id) => ({ id, title: "Plans", by_token: false, made_at: "2026-03-01T10:00:00Z", until: "2026-03-08T10:00:00Z", first_opened_at: null })),
        complete: false,
      },
    };
    expect(await violations(<AuthLayout><OwnSecurity {...props} /></AuthLayout>, props)).toEqual([]);
  });

  it("an error page", async () => {
    const props = { status: 404, message: "The page does not exist." };
    expect(await violations(<SiteLayout><ErrorPage {...props} /></SiteLayout>, props)).toEqual([]);
  });

  it("a listing page with visitor filters, a table of fields and a listing piece", async () => {
    const listing = listingDescription({
      visitor_filters: [
        { key: "q", label: "Search", input: "text", multiple: false, choices: [] },
        { key: "kind", label: "Kind", input: "choice", multiple: false, choices: [{ value: "a", label: "A" }] },
      ],
      visitor_sorts: [{ key: "best", label: "Best first" }],
      show: { style: "fields", layout: "table", fields: [{ name: "body", label: "Body" }] },
      feed: "/news/feed",
    });
    const piece = { kind: "listing" as const, id: "latest", title: "Latest", listing: listingDescription(), items: [{ id: "x", title: "Elsewhere", subtype: "article" }], displays: {}, markup: {}, media: {}, urls: { x: "/x" }, more: true };
    const layout = { ...LAYOUT, zones: { ...LAYOUT.zones, after_content: [piece] } };
    const props = {
      listing,
      parameter: null,
      chosen: { filters: {}, sort: null },
      results: { items: [entity()], total: 3, page: 1, page_size: 1, pages: 3, more: true },
      displays: {},
      markup: {},
      media: {},
      urls: {},
      layout,
    };
    expect(await violations(<SiteLayout><SiteListing {...props} /></SiteLayout>, props)).toEqual([]);
  });

  it("the search page with results, pages and a search piece", async () => {
    const piece = { kind: "search" as const, id: "find", title: null, action: "/search" };
    const layout = { ...LAYOUT, zones: { ...LAYOUT.zones, header: [piece] } };
    const props = {
      layout,
      search: { query: "boats", action: "/search", throttled: null },
      found: {
        items: [
          {
            id: "x",
            entity_type: "content",
            subtype: "article",
            language: "en",
            title: [{ text: "Boats", mark: true }, { text: " for hire" }],
            snippet: [{ text: "… our " }, { text: "boats", mark: true }, { text: " are …" }],
            href: "/x",
          },
        ],
        terms: ["boats"],
        total: 12,
        page: 1,
        page_size: 10,
        pages: 2,
        more: true,
      },
    };
    expect(await violations(<SiteLayout><SiteSearch {...props} /></SiteLayout>, { ...props, component: "Site/Search" })).toEqual([]);
  });

  it("finds what it looks for (the checks run)", async () => {
    const found = await violations(
      <SiteLayout>
        <h4>Skipped levels</h4>
        {/* eslint-disable-next-line jsx-a11y/alt-text -- the violation this test expects axe to find */}
        <img src="/x.png" />
        <button type="button" />
      </SiteLayout>,
      { layout: LAYOUT });
    expect(found.join("\n")).toMatch(/image-alt/);
    expect(found.join("\n")).toMatch(/button-name/);
    expect(found.join("\n")).toMatch(/heading-order|page-has-heading-one/);
  });

  it("the default theme's text colours meet WCAG AA (measured)", () => {
    const tokens = { text: "#1c2430", muted: "#4a5566", background: "#fbfbf8", surface: "#eef2f1", accent: "#0e5a63", accent_text: "#ffffff", link: "#0b5d8f" };
    const pairs: [keyof typeof tokens, keyof typeof tokens, number][] = [
      ["text", "background", 15.06],
      ["text", "surface", 13.83],
      ["muted", "background", 7.28],
      ["muted", "surface", 6.68],
      ["link", "background", 6.8],
      ["accent_text", "accent", 7.89],
    ];
    for (const [front, back, measured] of pairs) {
      expect(contrast(tokens[front], tokens[back])).toBe(measured);
      expect(measured).toBeGreaterThanOrEqual(4.5);
    }
  });
});
