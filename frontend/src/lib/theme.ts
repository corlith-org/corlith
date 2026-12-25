import type { PageStyles } from "../types/design";
import type { Arrangement, PageKind, ThemeProp, ZoneName } from "../types/contract";

/** The look when the server sends no theme (the admin) or the site uses none. */
export const BUILT_IN_THEME: ThemeProp = {
  id: null,
  version: null,
  preview: false,
  stylesheets: [],
  tokens: null,
  account_tokens: null,
  classes: [],
  zones: ["announcement", "header", "navigation", "after_content", "footer"],
  arrangements: { home: "single", item: "single", term: "single", listing: "single", search: "single", error: "single", account: "single" },
  logo: null,
};

const ZONES: readonly ZoneName[] = [
  "announcement",
  "header",
  "navigation",
  "feature",
  "before_content",
  "after_content",
  "sidebar_start",
  "sidebar_end",
  "footer",
];

const ARRANGEMENTS: readonly Arrangement[] = ["single", "sidebar_start", "sidebar_end", "two_sidebars"];

/** The kind of public page a component is; `null` for the admin (no theme applies there). */
export function pageKind(component: string): PageKind | null {
  if (component === "Site/Home") {
    return "home";
  }
  if (component === "Site/Entity" || component === "Site/Preview" || component === "Site/Card" || component === "Site/Plugin" || component === "Site/Account") {
    return "item";
  }
  if (component === "Site/Term") {
    return "term";
  }
  if (component === "Site/Listing") {
    return "listing";
  }
  if (component === "Site/Search") {
    return "search";
  }
  if (component === "Error" || component === "Site/Closed") {
    return "error";
  }
  if (component.startsWith("Auth/")) {
    return "account";
  }
  return null;
}

/** Whether `href` may be linked as a theme stylesheet: a plain path of this site (as the server checks). */
export function isThemeStyle(href: string): boolean {
  return href.startsWith("/") && !href.startsWith("//") && !href.includes("..") && href.length <= 512 && /^[A-Za-z0-9/._-]+$/.test(href);
}

/**
 * The stylesheets a page of `kind` links: the token stylesheet on every themed page — on account
 * pages the colours-only one, nothing else — and the theme's own stylesheets only on pages that take
 * no credentials, nothing in the admin. The sheets of the page's designs (`pageStyles`) come last, on
 * the same pages as the theme's.
 */
export function wantedStyles(theme: ThemeProp | undefined, kind: PageKind | null, pageStyles?: unknown): string[] {
  if (theme === undefined || kind === null) {
    return [];
  }
  if (kind === "account") {
    return typeof theme.account_tokens === "string" ? [theme.account_tokens].filter(isThemeStyle) : [];
  }
  const hrefs = theme.tokens === null ? [] : [theme.tokens];
  hrefs.push(...theme.stylesheets, ...sheetsOf(pageStyles));
  return hrefs.filter(isThemeStyle);
}

/** The sheets of a `page_styles` prop; none for anything else. */
function sheetsOf(pageStyles: unknown): string[] {
  const sheets: unknown = typeof pageStyles === "object" && pageStyles !== null && "sheets" in pageStyles ? pageStyles.sheets : null;
  return Array.isArray(sheets) ? sheets.filter((href) => typeof href === "string") : [];
}

/** What a page's own design says of the page itself (`PageStyles`), for pages whose kind shows designs. */
export interface PageFrame {
  frame: "theme" | "full_width" | "blank";
  hideTitle: boolean;
  /** The class of the page itself. */
  look: string | undefined;
  readingBar: boolean;
  snaps: boolean;
  dots: boolean;
  toTop: Exclude<PageStyles["to_top"], "none">;
}

/** {@link PageFrame} of a `page_styles` prop; the site's own for anything else, and on account pages. `usual`: the site's button to the top. */
export function pageFrame(kind: PageKind, pageStyles: unknown, usual?: unknown): PageFrame {
  const { frame, hide_title, class: look, reading_bar, snaps, dots, to_top: own } = (typeof pageStyles === "object" && pageStyles !== null && kind !== "account" ? pageStyles : {}) as Record<string, unknown>;
  const to_top = own ?? (kind === "account" ? undefined : usual);
  return {
    frame: frame === "full_width" || frame === "blank" ? frame : "theme",
    hideTitle: hide_title === true,
    look: typeof look === "string" && /^d-[a-z0-9]+$/.test(look) ? look : undefined,
    readingBar: reading_bar === true,
    snaps: snaps === true,
    dots: dots === true,
    toTop: to_top === "arrow" || to_top === "words" || to_top === "ring" ? to_top : undefined,
  };
}

/** How long a new page waits for the sheets of its designs. */
const SHEET_WAIT = 500;

/**
 * Fetch the sheets of the designs of the page about to be shown, so that it is not seen without
 * them; resolved once they are here, have failed or half a second has gone.
 */
export async function awaitSheets(doc: Document, component: string, props: Record<string, unknown> | undefined): Promise<void> {
  const kind = pageKind(component);
  if (kind === null || kind === "account") {
    return;
  }
  const linked = Array.from(doc.head.querySelectorAll("link[data-theme-style]")).map((link) => link.getAttribute("href"));
  const missing = sheetsOf(props?.page_styles).filter((href) => isThemeStyle(href) && !linked.includes(href));
  if (missing.length === 0) {
    return;
  }
  const arrivals = missing.map(
    (href) =>
      new Promise<void>((resolve) => {
        const link = doc.createElement("link");
        link.rel = "preload";
        link.setAttribute("as", "style");
        link.setAttribute("href", href);
        const arrived = () => {
          link.remove();
          resolve();
        };
        link.addEventListener("load", arrived);
        link.addEventListener("error", arrived);
        doc.head.appendChild(link);
      }),
  );
  await Promise.race([Promise.all(arrivals), new Promise((resolve) => setTimeout(resolve, SHEET_WAIT))]);
}

/** Make the theme stylesheet links of `doc` exactly `hrefs`, in order, after the frontend's own. */
export function syncStyles(doc: Document, hrefs: readonly string[]): void {
  const present = Array.from(doc.head.querySelectorAll<HTMLLinkElement>("link[data-theme-style]"));
  for (const link of present) {
    if (!hrefs.includes(link.getAttribute("href") ?? "")) {
      link.remove();
    }
  }
  const kept = present.filter((link) => link.isConnected);
  for (const [at, href] of hrefs.entries()) {
    if (!kept.some((link) => link.getAttribute("href") === href)) {
      const link = doc.createElement("link");
      link.rel = "stylesheet";
      link.setAttribute("href", href);
      link.setAttribute("data-theme-style", "");
      // Before the first kept one that comes later: which sheet wins is decided by their order.
      const later = hrefs.slice(at + 1);
      doc.head.insertBefore(link, kept.find((other) => later.includes(other.getAttribute("href") ?? "")) ?? null);
    }
  }
}

/** The theme prop as sent, with anything malformed replaced by the built-in look's values. */
export function normaliseTheme(value: unknown): ThemeProp {
  if (typeof value !== "object" || value === null) {
    return BUILT_IN_THEME;
  }
  const theme = value as Partial<ThemeProp>;
  const arrangements = { ...BUILT_IN_THEME.arrangements };
  for (const kind of Object.keys(arrangements) as PageKind[]) {
    const chosen = theme.arrangements?.[kind];
    if (chosen !== undefined && ARRANGEMENTS.includes(chosen)) {
      arrangements[kind] = chosen;
    }
  }
  return {
    id: typeof theme.id === "string" ? theme.id : null,
    version: typeof theme.version === "string" ? theme.version : null,
    preview: theme.preview === true,
    stylesheets: Array.isArray(theme.stylesheets) ? theme.stylesheets.filter((href) => typeof href === "string") : [],
    tokens: typeof theme.tokens === "string" ? theme.tokens : null,
    account_tokens: typeof theme.account_tokens === "string" ? theme.account_tokens : null,
    classes: Array.isArray(theme.classes) ? theme.classes.filter((name) => typeof name === "string" && /^theme-[A-Za-z0-9_-]+$/.test(name)) : [],
    zones: Array.isArray(theme.zones) ? theme.zones.filter((zone) => ZONES.includes(zone)) : BUILT_IN_THEME.zones,
    arrangements,
    logo: theme.logo ?? null,
    pieces: theme.pieces ?? {},
  };
}

/** Whether arrangement `arrangement` shows sidebar `zone`. */
export function showsSidebar(arrangement: Arrangement, zone: "sidebar_start" | "sidebar_end"): boolean {
  if (arrangement === "two_sidebars") {
    return true;
  }
  return arrangement === zone;
}

/** Whether `value` is a colour setting: `#rrggbb` in lower case (as the server requires). */
export function isColour(value: string): boolean {
  return /^#[0-9a-f]{6}$/.test(value);
}

function luminance(colour: string): number {
  const channel = (at: number) => {
    const value = parseInt(colour.slice(at, at + 2), 16) / 255;
    return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5);
}

/** The WCAG contrast ratio of two `#rrggbb` colours, rounded down to two places; `null` when either is not one. */
export function contrast(a: string, b: string): number | null {
  if (!isColour(a) || !isColour(b)) {
    return null;
  }
  const light = Math.max(luminance(a), luminance(b));
  const dark = Math.min(luminance(a), luminance(b));
  return Math.floor(((light + 0.05) / (dark + 0.05)) * 100) / 100;
}
