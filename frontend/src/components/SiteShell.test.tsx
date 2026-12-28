import { screen, within } from "@testing-library/react";
import type { ReactNode } from "react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { AdminLayout } from "../layouts/AdminLayout";
import { BUILT_IN_THEME } from "../lib/theme";
import { listingDescription } from "../test/fixtures";
import { ANONYMOUS, renderWithPage, spyVisits, userAuth, visit } from "../test/harness";
import type { Layout, NavLink, Piece, ThemeProp } from "../types/contract";
import { menuLinks, PieceView } from "./Pieces";
import { loadDocumentView } from "./PluginDocument";
import { SiteShell } from "./SiteShell";

function nav(id: string, title: string): NavLink {
  return { id, title, href: `/${id}`, external: false, active: false, in_trail: false, children: [] };
}

const LAYOUT: Layout = {
  canonical_url: "https://example.com/",
  menus: { main: [nav("about", "About")], footer: [nav("privacy", "Privacy")] },
  breadcrumbs: [],
  meta: { title: "", description: "", noindex: false, og: { title: "", description: "", type: "website", url: "", site_name: "" } },
};

function theme(overrides: Partial<ThemeProp> = {}): ThemeProp {
  return {
    ...BUILT_IN_THEME,
    id: "harbour",
    version: "1.0.0",
    stylesheets: ["/theme-assets/harbour/0123456789abcdef/theme.css"],
    tokens: "/theme-tokens/harbour/0123456789abcdef.css",
    classes: ["theme-density-compact"],
    zones: ["announcement", "header", "navigation", "feature", "before_content", "after_content", "sidebar_start", "sidebar_end", "footer"],
    arrangements: { home: "single", item: "sidebar_end", term: "two_sidebars", listing: "single", search: "single", error: "single", account: "single" },
    ...overrides,
  };
}

function styles(): (string | null)[] {
  return Array.from(document.head.querySelectorAll("link[data-theme-style]")).map((link) => link.getAttribute("href"));
}

// As the page does before it shows a plugin's piece; else a test can end while it still loads.
beforeAll(() => loadDocumentView());

afterEach(() => {
  document.head.querySelectorAll("link").forEach((link) => {
    link.remove();
  });
});

describe("SiteShell", () => {
  it("gives a designed page the whole width, or the whole page, and its own look", () => {
    const piece = { feature: [{ kind: "text", id: "p", title: null, text: "Offer" }] } as unknown as Layout["zones"];
    const design = (frame: string) => ({ sheets: [], frame, hide_title: false, class: "d-abcdefghij" });
    const shown = (kind: "item" | "account", frame: string) => renderWithPage(<SiteShell kind={kind}>Body</SiteShell>, { auth: ANONYMOUS, layout: { ...LAYOUT, zones: piece }, theme: theme(), page_styles: design(frame) });
    const full = shown("item", "full_width");
    expect(screen.getByRole("banner")).toBeInTheDocument();
    expect(document.querySelector(".site-body")).toHaveClass("site-body--full");
    // On the page inside, after the messages, which it may not hide.
    const look = document.querySelector(".d-abcdefghij");
    expect(look?.parentElement).toBe(screen.getByRole("main"));
    expect(look).toHaveTextContent("Body");
    full.unmount();
    const blank = shown("item", "blank");
    expect(screen.queryByRole("banner")).toBeNull();
    expect(screen.queryByRole("contentinfo")).toBeNull();
    expect(document.querySelector("[data-zone]")).toBeNull();
    expect(screen.getByRole("link", { name: "Skip to main content" })).toBeInTheDocument();
    blank.unmount();
    // No design reaches a page that takes credentials.
    shown("account", "blank");
    expect(screen.getByRole("banner")).toBeInTheDocument();
    expect(document.querySelector(".d-abcdefghij")).toBeNull();
  });

  it("draws the built-in look without a theme: branding, main menu, footer", () => {
    renderWithPage(<SiteShell kind="home">Body</SiteShell>, { auth: ANONYMOUS, layout: LAYOUT });
    const root = document.querySelector(".corlith-site");
    expect(root).not.toHaveClass("corlith-themed");
    expect(root).toHaveAttribute("data-arrangement", "single");
    const banner = within(screen.getByRole("banner"));
    expect(banner.getByRole("link", { name: "Test Site" })).toHaveAttribute("href", "/");
    expect(banner.getByRole("navigation", { name: "Main" })).toHaveTextContent("About");
    expect(banner.getByRole("link", { name: "Log in" })).toBeInTheDocument();
    expect(within(screen.getByRole("contentinfo")).getByRole("navigation", { name: "Footer" })).toHaveTextContent("Privacy");
    expect(screen.getByRole("main")).toHaveTextContent("Body");
    expect(screen.getByRole("link", { name: "Skip to main content" })).toHaveAttribute("href", "#main");
    expect(styles()).toEqual([]);
  });

  it("leads to what plugins have for the person signed in, when there is any", () => {
    const { unmount } = renderWithPage(<SiteShell kind="home">Body</SiteShell>, { auth: { ...userAuth([]), account: "/fr/account" }, layout: LAYOUT });
    const account = within(screen.getByRole("navigation", { name: "Account" }));
    expect(account.getByRole("link", { name: "Your account" })).toHaveAttribute("href", "/fr/account");
    unmount();
    renderWithPage(<SiteShell kind="home">Body</SiteShell>, { auth: userAuth([]), layout: LAYOUT });
    expect(screen.queryByRole("link", { name: "Your account" })).toBeNull();
  });

  it("has a place below the content without a theme", () => {
    renderWithPage(<SiteShell kind="item">Body</SiteShell>, { auth: ANONYMOUS, layout: { ...LAYOUT, zones: { after_content: [{ kind: "text", id: "a", title: null, text: "Read next" }], feature: [{ kind: "text", id: "b", title: null, text: "Not here" }] } } });
    const main = screen.getByRole("main");
    expect(main).toHaveTextContent(/Body.*Read next/);
    expect(screen.getByText("Read next").closest(".site-footer")).toBeNull();
    expect(screen.queryByText("Not here")).not.toBeInTheDocument();
  });

  it("leaves no panel where a piece floats, nor a zone where none shows anything", () => {
    const plugin = (id: string, body: object[]) => ({ kind: "plugin", id, title: null, plugin: "shop", document: { title: "", body } }) as unknown as Piece;
    const floating = { type: "floating", corner: "bottom_right", children: [{ type: "text", text: "Ask us" }] };
    const draw = (pieces: Piece[]) => {
      const { unmount } = renderWithPage(<SiteShell kind="item">Body</SiteShell>, { auth: ANONYMOUS, layout: { ...LAYOUT, zones: { after_content: pieces } } });
      const zone = document.querySelector("[data-zone=after_content]");
      const seen = zone === null ? null : [zone.className, ...[...zone.querySelectorAll(".piece")].map((piece) => piece.className)];
      unmount();
      return seen;
    };
    expect(draw([plugin("a", [])])).toBeNull();
    expect(draw([plugin("a", [floating])])).toEqual(["zone zone--bar zone--floating", "piece piece--floating"]);
    expect(draw([plugin("a", [floating]), plugin("b", []), plugin("c", [{ type: "text", text: "Read on" }])])).toEqual(["zone", "piece piece--floating", "piece"]);
    expect(draw([plugin("a", [floating, { type: "text", text: "Read on" }])])).toEqual(["zone", "piece"]);
  });

  it("leaves the account links out for a visitor when the site hides them", () => {
    renderWithPage(<SiteShell kind="home">Body</SiteShell>, {
      site: { name: "Test Site", account_links: false },
      auth: ANONYMOUS,
      layout: LAYOUT,
    });
    expect(screen.queryByRole("link", { name: "Log in" })).not.toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Account" })).not.toBeInTheDocument();
    expect(document.querySelector('a[href="/login"]')).toBeNull();
  });

  it("keeps a signed-in person's account links whatever the site shows visitors", () => {
    renderWithPage(<SiteShell kind="home">Body</SiteShell>, {
      site: { name: "Test Site", account_links: false },
      layout: LAYOUT,
    });
    const account = within(screen.getByRole("navigation", { name: "Account" }));
    expect(account.getByRole("button", { name: "Log out" })).toBeInTheDocument();
  });

  it("applies a theme: its classes, arrangement, stylesheets and logo", () => {
    renderWithPage(<SiteShell kind="item">Body</SiteShell>, {
      layout: LAYOUT,
      theme: theme({ logo: { url: "/files/1", width: 40, height: 20 } }),
    });
    const root = document.querySelector(".corlith-site");
    expect(root).toHaveClass("corlith-themed", "theme-density-compact");
    expect(root).toHaveAttribute("data-kind", "item");
    expect(root).toHaveAttribute("data-arrangement", "sidebar_end");
    expect(styles()).toEqual(["/theme-tokens/harbour/0123456789abcdef.css", "/theme-assets/harbour/0123456789abcdef/theme.css"]);
    const logo = document.querySelector(".site-branding__logo");
    expect(logo).toHaveAttribute("src", "/files/1");
    expect(logo).toHaveAttribute("alt", "");
    // Zones without pieces show nothing (no empty landmarks).
    expect(screen.queryByRole("complementary")).not.toBeInTheDocument();
    expect(screen.queryByRole("region")).not.toBeInTheDocument();
  });

  it("gives credential pages the theme's stylesheets and scope", () => {
    renderWithPage(<SiteShell kind="account">Form</SiteShell>, {
      auth: ANONYMOUS,
      theme: theme({ account_tokens: "/theme-tokens/harbour/fedcba9876543210.css" }),
    });
    const root = document.querySelector(".corlith-site");
    expect(root).toHaveClass("corlith-themed", "theme-density-compact");
    expect(styles()).toEqual(["/theme-tokens/harbour/0123456789abcdef.css", "/theme-assets/harbour/0123456789abcdef/theme.css"]);
    expect(screen.queryByRole("link", { name: "Log in" })).not.toBeInTheDocument();
    expect(screen.getByRole("main")).toHaveClass("site-main--account");
  });

  it("removes theme stylesheets in the admin", () => {
    renderWithPage(<SiteShell kind="home">Body</SiteShell>, { theme: theme() });
    expect(styles()).toHaveLength(2);
    renderWithPage(<AdminLayout>Admin</AdminLayout>, {});
    expect(styles()).toEqual([]);
  });

  it("says that a shared page is a preview, and until when, whatever its design hides", () => {
    const design = { sheets: [], frame: "whole_page", hide_title: false, class: "d-abcdefghij" };
    renderWithPage(<SiteShell kind="item">Body</SiteShell>, { theme: theme(), page_styles: design, shared_preview: { until: "2027-01-08T09:00:00Z" } });
    const bar = screen.getByRole("region", { name: "Preview of something that is not published" });
    expect(bar).toHaveTextContent(/newest saved version and may still change.*works until.*2027.*, or until the version is published/);
  });

  it("announces a preview and ends it", async () => {
    const visits = spyVisits();
    renderWithPage(<SiteShell kind="home">Body</SiteShell>, { theme: theme({ preview: true }) });
    expect(screen.getByText(/You are previewing the theme harbour/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "End preview" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/themes/preview", method: "delete" });
  });

  it("places pieces into zones, sidebars only where the arrangement has them", () => {
    const text = (id: string, title: string | null, body: string): Piece => ({ kind: "text", id, title, text: body });
    const pieces: ThemeProp["pieces"] = {
      announcement: [text("a", null, "Closed on Monday")],
      header: [{ kind: "branding", id: "b", title: null, show_logo: false }],
      navigation: [{ kind: "menu", id: "m", title: "Sections", menu: "main", links: [nav("news", "News")] }],
      feature: [text("f", "Welcome", "Hello")],
      before_content: [text("bc", "Before", "Up")],
      after_content: [text("ac", "After", "Down")],
      sidebar_start: [text("ss", "Start", "Left")],
      sidebar_end: [text("se", "End", "Right")],
      footer: [text("ft", "Contact", "Write to us")],
    };
    const { unmount } = renderWithPage(<SiteShell kind="term">Body</SiteShell>, { layout: LAYOUT, theme: theme({ pieces, logo: { url: "/files/1", width: null, height: null } }) });
    expect(screen.getByRole("region", { name: "Announcement" })).toHaveTextContent("Closed on Monday");
    expect(screen.getByRole("region", { name: "Feature" })).toHaveTextContent("Hello");
    expect(screen.getByRole("navigation", { name: "Sections" })).toHaveTextContent("News");
    expect(screen.queryByRole("navigation", { name: "Main" })).not.toBeInTheDocument();
    expect(document.querySelector(".site-branding__logo")).toBeNull();
    expect(screen.getByRole("complementary", { name: "Start sidebar" })).toHaveTextContent("Left");
    expect(screen.getByRole("complementary", { name: "End sidebar" })).toHaveTextContent("Right");
    const main = screen.getByRole("main");
    expect(main).toHaveTextContent(/Up.*Body.*Down/);
    expect(within(main).getByRole("region", { name: "Before content" })).toBeInTheDocument();
    expect(within(main).getByRole("region", { name: "After content" })).toBeInTheDocument();
    expect(within(screen.getByRole("contentinfo")).getByRole("heading", { name: "Contact" })).toBeInTheDocument();
    expect(screen.queryByText("Privacy")).not.toBeInTheDocument();
    unmount();
    // The single arrangement has no sidebars; a theme without a zone shows none of its pieces.
    renderWithPage(<SiteShell kind="home">Body</SiteShell>, { theme: theme({ pieces, zones: ["header", "footer"] }) });
    expect(screen.queryByRole("complementary")).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Announcement" })).not.toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Sections" })).not.toBeInTheDocument();
  });

  it("takes a page's pieces from its layout before the theme's", () => {
    renderWithPage(<SiteShell kind="home">Body</SiteShell>, {
      layout: { ...LAYOUT, zones: { feature: [{ kind: "text", id: "from-layout", title: "From the layout", text: "x" }] } },
      theme: theme({ pieces: { feature: [{ kind: "text", id: "from-theme", title: "From the theme", text: "y" }] } }),
    });
    expect(screen.getByRole("heading", { name: "From the layout" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "From the theme" })).not.toBeInTheDocument();
  });

  it("drops the header and footer zones a theme does not have, keeping the landmarks", () => {
    renderWithPage(<SiteShell kind="home">Body</SiteShell>, { layout: LAYOUT, theme: theme({ zones: [] }) });
    expect(screen.getByRole("banner")).not.toHaveAttribute("data-zone");
    expect(screen.queryByRole("link", { name: "Test Site" })).not.toBeInTheDocument();
    expect(screen.getByRole("contentinfo")).toHaveTextContent("Test Site");
  });

  it("draws Corlith's focus ring beside the themed root on every page kind, search and listing included", () => {
    const kinds = ["home", "item", "term", "listing", "search", "error", "account"] as const;
    expect(Object.keys(theme().arrangements).sort()).toEqual([...kinds].sort());
    for (const kind of kinds) {
      const { container, unmount } = renderWithPage(<SiteShell kind={kind}>Body</SiteShell>, { layout: LAYOUT, theme: theme() });
      const root = container.querySelector(".corlith-site");
      expect(root, kind).not.toBeNull();
      expect(container.querySelectorAll(".corlith-focus-ring"), kind).toHaveLength(1);
      expect(root?.querySelector(".corlith-focus-ring"), kind).toBeNull();
      unmount();
    }
  });
});

describe("PieceView", () => {
  const show = (piece: Piece) => renderWithPage(<PieceView piece={piece} site="Test Site" logo={null} />);

  it("renders every kind as text, never markup", () => {
    show({ kind: "text", id: "t", title: "<b>Title</b>", text: "<script>alert(1)</script>" });
    expect(screen.getByRole("heading", { name: "<b>Title</b>" })).toBeInTheDocument();
    expect(screen.getByText("<script>alert(1)</script>")).toBeInTheDocument();
    expect(document.querySelector("section script")).toBeNull();
  });

  it("takes the site's own address in full for the site", () => {
    const terms = [
      { id: "1", title: "Here", href: "HTTPS://Example.com:443/x" },
      { id: "2", title: "Port", href: "https://example.com:444/x" },
    ];
    renderWithPage(<PieceView piece={{ kind: "terms", id: "t", title: null, terms }} site="Test Site" logo={null} />, { layout: LAYOUT });
    expect(screen.getByRole("link", { name: "Here" })).toHaveAttribute("rel", "noopener noreferrer");
    expect(screen.getByRole("link", { name: "Port" })).toHaveAttribute("rel", "noopener noreferrer nofollow");
  });

  it("links terms on this site through Inertia, others only when http(s)", () => {
    show({
      kind: "terms",
      id: "t",
      title: null,
      terms: [
        { id: "1", title: "Local", href: "/term/1" },
        { id: "2", title: "Remote", href: "https://example.org/x" },
        { id: "3", title: "Script", href: "javascript:alert(1)" },
        { id: "4", title: "Protocol relative", href: "//evil.example/" },
      ],
    });
    expect(screen.getByRole("link", { name: "Local" })).toHaveAttribute("href", "/term/1");
    expect(screen.getByRole("link", { name: "Remote" })).toHaveAttribute("rel", "noopener noreferrer nofollow");
    expect(screen.queryByRole("link", { name: "Script" })).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Protocol relative" })).not.toBeInTheDocument();
    expect(screen.getByText("Script")).toBeInTheDocument();
  });

  it("shows listings, plugin items and content pieces", () => {
    const piece = { kind: "listing" as const, id: "l", title: "Latest", listing: listingDescription(), displays: {}, markup: {}, media: {}, urls: { a: "/news/a" } };
    const { unmount } = show({ ...piece, items: [{ id: "a", title: "First", subtype: "article" }], more: true });
    expect(screen.getByRole("heading", { level: 3, name: "First" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "First" })).toHaveAttribute("href", "/news/a");
    expect(screen.getByRole("link", { name: "More: News" })).toHaveAttribute("href", "/news");
    unmount();
    // Without more results, or without a page to go to, there is no "More" link.
    const second = show({ ...piece, title: null, listing: listingDescription({ path: null }), items: [{ id: "a", title: "First", subtype: "article" }], more: true });
    expect(screen.getByRole("region", { name: "News" })).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: /More/ })).not.toBeInTheDocument();
    second.unmount();
    const third = show({ kind: "plugin", plugin: "events", id: "p", title: "Events", items: [{ text: "Fair", href: "/events/1" }, { text: "Plain", href: null }] });
    expect(screen.getByRole("link", { name: "Fair" })).toHaveAttribute("href", "/events/1");
    expect(screen.getByText("Plain")).toBeInTheDocument();
    third.unmount();
    show({
      kind: "content",
      id: "c",
      title: null,
      item: { id: "i", title: "About us" },
      display: {
        entity_type: "block",
        subtype: "basic",
        id: "i",
        presentation: "full",
        items: [{ kind: "field", key: "body", field: "body", label: "Body", label_position: "none", multiple: false, values: [{ kind: "text", text: "We make things." }] }],
      },
      markup: {},
      media: {},
      urls: {},
    });
    expect(screen.getByRole("region", { name: "About us" })).toHaveTextContent("We make things.");
  });

  it("renders branding with and without the logo, and menus", () => {
    const { unmount } = renderWithPage(<PieceView piece={{ kind: "branding", id: "b", title: null, show_logo: true }} site="Test Site" logo={{ url: "/files/9", width: null, height: null }} />);
    expect(document.querySelector("img")).toHaveAttribute("src", "/files/9");
    unmount();
    show({ kind: "menu", id: "m", title: null, menu: "footer", links: [nav("x", "X")] });
    expect(screen.getByRole("navigation", { name: "footer" })).toHaveTextContent("X");
  });

  it("ignores unknown kinds and menus that do not exist", () => {
    const { container } = show({ kind: "unknown", id: "u", title: null } as unknown as Piece);
    expect(container).toBeEmptyDOMElement();
    expect(menuLinks(undefined, "main")).toEqual([]);
    expect(menuLinks({ main: [] }, "constructor")).toEqual([]);
  });
});

/** Seventeenth review H5: without a boundary React takes the whole document away. */
describe("a page that cannot be drawn", () => {
  const Broken = (): never => {
    throw new RangeError("Invalid option");
  };

  it.each([
    ["the site", ({ children }: { children: ReactNode }) => <SiteShell kind="error">{children}</SiteShell>],
    ["the administration", AdminLayout],
  ])("leaves the frame of %s", (_, Frame) => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => undefined);
    renderWithPage(<Frame><Broken /></Frame>);
    expect(screen.getByRole("alert")).toHaveTextContent("could not be shown");
    expect(screen.getByRole("main")).toBeInTheDocument();
    expect(logged).toHaveBeenCalled();
    logged.mockRestore();
  });
});

describe("SiteShell and languages", () => {
  const french = {
    code: "fr",
    name: "Français",
    dir: "ltr" as const,
    source: "url" as const,
    default: "en",
    enabled: [
      { code: "en", name: "English", dir: "ltr" as const },
      { code: "ar", name: "العربية", dir: "rtl" as const },
      { code: "fr", name: "Français", dir: "ltr" as const },
    ],
  };

  afterEach(() => {
    document.documentElement.removeAttribute("dir");
    document.documentElement.lang = "en";
  });

  it("gives credential pages the page's lang and dir, and the site theme stylesheets", () => {
    renderWithPage(<SiteShell kind="account">Form</SiteShell>, {
      auth: ANONYMOUS,
      theme: theme({ account_tokens: "/theme-tokens/harbour/fedcba9876543210.css" }),
      language: { ...french, code: "ar", name: "العربية", dir: "rtl" },
    });
    expect(document.documentElement.lang).toBe("ar");
    expect(document.documentElement.dir).toBe("rtl");
    expect(styles()).toEqual(["/theme-tokens/harbour/0123456789abcdef.css", "/theme-assets/harbour/0123456789abcdef/theme.css"]);
  });

  it("shows the language switcher in the themed header", () => {
    renderWithPage(<SiteShell kind="home">Body</SiteShell>, {
      auth: ANONYMOUS,
      theme: theme(),
      language: french,
      layout: {
        ...LAYOUT,
        languages: [
          { code: "en", name: "English", dir: "ltr", href: "/", current: false, available: true },
          { code: "fr", name: "Français", dir: "ltr", href: "/fr", current: true, available: true },
        ],
      },
    });
    const switcher = within(within(screen.getByRole("banner")).getByRole("navigation", { name: "Languages" }));
    expect(switcher.getByRole("link", { name: "English" })).toHaveAttribute("hreflang", "en");
    expect(document.documentElement.lang).toBe("fr");
  });

  it("marks a content piece shown in a fallback language with that language", () => {
    const piece = (language: string): Piece => ({
      kind: "content",
      id: "c",
      title: null,
      item: { id: "i", title: "Opening hours", language },
      display: { entity_type: "block", subtype: "basic", id: "i", presentation: "full", items: [] },
      markup: {},
      media: {},
      urls: {},
    });
    const fallback = renderWithPage(<PieceView piece={piece("ar")} site="S" logo={null} />, { language: french });
    const marked = document.querySelector(".piece-content");
    expect(marked).toHaveAttribute("lang", "ar");
    expect(marked).toHaveAttribute("dir", "rtl");
    fallback.unmount();
    renderWithPage(<PieceView piece={piece("fr")} site="S" logo={null} />, { language: french });
    expect(document.querySelector(".piece-content")).not.toHaveAttribute("lang");
  });
});
