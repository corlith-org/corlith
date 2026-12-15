import { afterEach, describe, expect, it } from "vitest";
import type { ThemeProp } from "../types/contract";
import { BUILT_IN_THEME, contrast, isColour, isThemeStyle, normaliseTheme, pageKind, showsSidebar, syncStyles, wantedStyles } from "./theme";

const THEME: ThemeProp = {
  ...BUILT_IN_THEME,
  id: "harbour",
  version: "1.0.0",
  stylesheets: ["/theme-assets/harbour/0123456789abcdef/theme.css"],
  tokens: "/theme-tokens/harbour/0123456789abcdef.css",
  account_tokens: "/theme-tokens/harbour/fedcba9876543210.css",
};

afterEach(() => {
  document.head.querySelectorAll("link").forEach((link) => {
    link.remove();
  });
});

describe("pageKind", () => {
  it("maps public components to page kinds and the admin to none", () => {
    expect(pageKind("Site/Home")).toBe("home");
    expect(pageKind("Site/Entity")).toBe("item");
    expect(pageKind("Site/Preview")).toBe("item");
    expect(pageKind("Site/Term")).toBe("term");
    expect(pageKind("Site/Listing")).toBe("listing");
    expect(pageKind("Error")).toBe("error");
    expect(pageKind("Auth/Login")).toBe("account");
    expect(pageKind("Admin/Dashboard")).toBeNull();
  });
});

describe("wantedStyles", () => {
  it("links the tokens everywhere themed, the theme's own stylesheets never on account pages", () => {
    expect(wantedStyles(THEME, "home")).toEqual([THEME.tokens, ...THEME.stylesheets]);
    // Account pages: the colours-only token sheet, never the fonts' (thirteenth review D9).
    expect(wantedStyles(THEME, "account")).toEqual([THEME.account_tokens]);
    expect(wantedStyles({ ...THEME, account_tokens: null }, "account")).toEqual([]);
    expect(wantedStyles({ ...THEME, account_tokens: "https://evil.example/x.css" }, "account")).toEqual([]);
    expect(wantedStyles(THEME, null)).toEqual([]);
    expect(wantedStyles(undefined, "home")).toEqual([]);
    expect(wantedStyles(BUILT_IN_THEME, "home")).toEqual([]);
  });

  it("drops anything that is not a plain path of this site", () => {
    const hostile: ThemeProp = {
      ...THEME,
      tokens: "https://evil.example/x.css",
      stylesheets: ["//evil.example/x.css", "/a/../b.css", "/ok.css", "/x.css\"><script>"],
    };
    expect(wantedStyles(hostile, "home")).toEqual(["/ok.css"]);
    expect(isThemeStyle("/theme-assets/t/0/a-b_c.css")).toBe(true);
    expect(isThemeStyle(`/${"a".repeat(600)}`)).toBe(false);
  });
});

describe("syncStyles", () => {
  it("adds missing links in order, keeps present ones and removes stale ones", () => {
    const stale = document.createElement("link");
    stale.setAttribute("data-theme-style", "");
    stale.setAttribute("href", "/old.css");
    const own = document.createElement("link");
    own.setAttribute("href", "/build/app.css");
    document.head.append(own, stale);
    syncStyles(document, ["/a.css", "/b.css"]);
    let links = Array.from(document.head.querySelectorAll("link[data-theme-style]")).map((link) => link.getAttribute("href"));
    expect(links).toEqual(["/a.css", "/b.css"]);
    expect(document.head.querySelector('link[href="/build/app.css"]')).not.toBeNull();
    const first = document.head.querySelector('link[href="/a.css"]');
    syncStyles(document, ["/a.css"]);
    links = Array.from(document.head.querySelectorAll("link[data-theme-style]")).map((link) => link.getAttribute("href"));
    expect(links).toEqual(["/a.css"]);
    expect(document.head.querySelector('link[href="/a.css"]')).toBe(first);
    expect(first).toHaveAttribute("rel", "stylesheet");
    syncStyles(document, []);
    expect(document.head.querySelectorAll("link[data-theme-style]")).toHaveLength(0);
  });
});

describe("normaliseTheme", () => {
  it("falls back to the built-in look for anything malformed", () => {
    expect(normaliseTheme(undefined)).toBe(BUILT_IN_THEME);
    expect(normaliseTheme("x")).toBe(BUILT_IN_THEME);
    const theme = normaliseTheme({
      id: 1,
      version: "2",
      preview: "yes",
      stylesheets: ["/a.css", 3],
      tokens: 5,
      classes: ["theme-ok", "evil class", 7, "notheme"],
      zones: ["header", "content", "sidebar_end"],
      arrangements: { item: "sidebar_end", term: "diagonal" },
    });
    expect(theme).toMatchObject({
      id: null,
      version: "2",
      preview: false,
      stylesheets: ["/a.css"],
      tokens: null,
      classes: ["theme-ok"],
      zones: ["header", "sidebar_end"],
      logo: null,
      pieces: {},
    });
    expect(theme.arrangements).toEqual({ home: "single", item: "sidebar_end", term: "single", listing: "single", search: "single", error: "single", account: "single" });
    expect(normaliseTheme({ zones: "x" }).zones).toEqual(BUILT_IN_THEME.zones);
    expect(normaliseTheme({ stylesheets: "x", classes: "y" })).toMatchObject({ stylesheets: [], classes: [] });
  });
});

describe("showsSidebar", () => {
  it("shows the sidebars of the arrangement only", () => {
    expect(showsSidebar("single", "sidebar_start")).toBe(false);
    expect(showsSidebar("sidebar_end", "sidebar_end")).toBe(true);
    expect(showsSidebar("sidebar_end", "sidebar_start")).toBe(false);
    expect(showsSidebar("two_sidebars", "sidebar_start")).toBe(true);
  });
});

describe("contrast", () => {
  it("computes WCAG ratios like the server", () => {
    expect(contrast("#000000", "#ffffff")).toBe(21);
    expect(contrast("#777777", "#ffffff")).toBe(4.47);
    expect(contrast("#ffffff", "#777777")).toBe(4.47);
    expect(contrast("red", "#ffffff")).toBeNull();
    expect(contrast("#ffffff", "#FFF")).toBeNull();
    expect(isColour("#a1b2c3")).toBe(true);
    expect(isColour("#A1B2C3")).toBe(false);
  });
});
