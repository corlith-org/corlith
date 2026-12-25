/**
 * What the site's own script counts on a page for the plugins that declared it (`theme.measures`)
 * and what visitors do with the pieces of those that ask (`data-counted`): never who, and nothing in the visitor's browser is written or read. Loaded only where something
 * is measured.
 *
 * Counts are sent when the page is left or hidden; how far was scrolled and how long the page was
 * looked at once for each page, when it is first left.
 */
import type { PageMeasure } from "../types/contract";

export const MEASURED_URL = "/plugins/-/measured";

interface Watch {
  path: string;
  measures: PageMeasure[];
  /** By plugin and measure: a visit within the page brings the same ones anew. */
  counts: Map<string, number>;
  /** What was done with pieces: `<plugin> <piece> <placement> <interaction>`, and how often. */
  pieces: Map<string, number>;
  since: number;
  depth: number;
  told: boolean;
}

const keyOf = ({ plugin, name }: PageMeasure): string => `${plugin}/${name}`;

let now: Watch | null = null;

function depth(): number {
  const { scrollHeight } = document.documentElement;
  return scrollHeight <= 0 ? 0 : Math.min(100, Math.round(((window.scrollY + window.innerHeight) / scrollHeight) * 100));
}

function count(matches: (measure: PageMeasure) => boolean): void {
  for (const measure of now?.measures ?? []) {
    if (matches(measure)) {
      now?.counts.set(keyOf(measure), (now.counts.get(keyOf(measure)) ?? 0) + 1);
    }
  }
}

/** Something was done with the piece `target` is in, if its plugin asks. */
function used(target: Element, interaction: "view" | "click" | "dismiss" | "submit"): void {
  // What another plugin shows inside a piece is not the piece's.
  const counted = target.closest<HTMLElement>("[data-counted], .ui-piece")?.dataset.counted;
  if (now === null || counted === undefined) {
    return;
  }
  const key = `${counted} ${interaction}`;
  now.pieces.set(key, (now.pieces.get(key) ?? 0) + 1);
}

let stopWatching = (): void => undefined;

/** Tell once of each piece that comes into view: of one that floats or opens, when that does. */
function watchViews(): void {
  stopWatching();
  if (typeof IntersectionObserver === "undefined") {
    return;
  }
  const seen = new Set<string>();
  const watched = new WeakSet<Element>();
  const views = new IntersectionObserver((entries) => {
    for (const { isIntersecting, target, boundingClientRect } of entries) {
      const piece = target.closest<HTMLElement>("[data-counted]")?.dataset.counted ?? "";
      if (isIntersecting && boundingClientRect.height > 0 && !seen.has(piece)) {
        seen.add(piece);
        used(target, "view");
      }
    }
  });
  const look = () => {
    for (const piece of document.querySelectorAll("[data-counted]")) {
      const over = piece.querySelectorAll(".ui-floating, .ui-popup");
      for (const target of over.length > 0 ? over : [piece]) {
        if (!watched.has(target)) {
          watched.add(target);
          views.observe(target);
        }
      }
    }
  };
  const changes = new MutationObserver(look);
  // The page is drawn a moment after it arrived.
  const timer = setTimeout(() => {
    look();
    changes.observe(document.body, { childList: true, subtree: true });
  }, 200);
  stopWatching = () => {
    clearTimeout(timer);
    changes.disconnect();
    views.disconnect();
  };
}

/** Whether a link goes where `pattern` says: a path of this site, or a host with or without a path. */
function follows(link: URL, pattern: string): boolean {
  if (pattern.startsWith("/")) {
    return link.origin === location.origin && link.pathname.startsWith(pattern);
  }
  const [host = "", ...rest] = pattern.split("/");
  return link.host === host.toLowerCase() && link.pathname.startsWith(`/${rest.join("/")}`);
}

function onClick(event: MouseEvent): void {
  const pressed = event.button <= 1 && event.target instanceof Element ? event.target.closest("a[href], button") : null;
  if (pressed !== null && !(pressed instanceof HTMLButtonElement && pressed.type === "submit")) {
    // A window that is closed says so itself, however it was.
    if (!pressed.matches("[data-dismiss]")) {
      used(pressed, "click");
    } else if (pressed.closest("dialog") === null) {
      used(pressed, "dismiss");
    }
  }
  const anchor = event.button <= 1 && event.target instanceof Element ? event.target.closest("a[href]") : null;
  if (!(anchor instanceof HTMLAnchorElement) || !/^https?:$/.test(anchor.protocol)) {
    return;
  }
  const link = new URL(anchor.href);
  const outside = link.origin !== location.origin;
  const file = anchor.hasAttribute("download") || (!outside && link.pathname.startsWith("/files/"));
  count(({ what, pattern }) =>
    what === "clicks" ? follows(link, pattern ?? "") : what === "downloads" ? file : what === "outside_links" && outside,
  );
}

function onSubmit(event: SubmitEvent): void {
  // A search or a filter only asks for a page.
  if (event.target instanceof HTMLFormElement && event.target.method !== "get") {
    count(({ what }) => what === "submissions");
    used(event.target, "submit");
  }
}

function onClose(event: Event): void {
  if (event.target instanceof Element && event.target.matches(".ui-popup")) {
    used(event.target, "dismiss");
  }
}

/** Send what was counted on the page so far. */
export function tell(): void {
  if (now === null) {
    return;
  }
  const { path, measures, counts, since, told } = now;
  const once = { scroll_depth: now.depth, time_on_page: Math.round((performance.now() - since) / 1000) };
  const found = measures.flatMap((measure) => {
    const value = measure.what === "scroll_depth" || measure.what === "time_on_page" ? (told ? 0 : once[measure.what]) : (counts.get(keyOf(measure)) ?? 0);
    return value === 0 ? [] : [{ plugin: measure.plugin, measure: measure.name, value }];
  });
  const pieces = [...now.pieces].map(([key, value]) => {
    const [plugin, piece, placement, interaction] = key.split(" ");
    return { plugin, piece, placement, interaction, value };
  });
  now.counts = new Map();
  now.pieces = new Map();
  now.told = true;
  if (found.length + pieces.length > 0) {
    navigator.sendBeacon(MEASURED_URL, new Blob([JSON.stringify({ path, found, pieces })], { type: "application/json" }));
  }
}

function listen(): void {
  document.addEventListener("click", onClick, true);
  document.addEventListener("auxclick", onClick, true);
  document.addEventListener("submit", onSubmit, true);
  document.addEventListener("close", onClose, true);
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") {
      tell();
    }
  });
  window.addEventListener("pagehide", tell);
  window.addEventListener(
    "scroll",
    () => {
      if (now !== null) {
        now.depth = Math.max(now.depth, depth());
      }
    },
    { passive: true },
  );
}

let listening = false;

/**
 * The page at `path` is shown, on which `measures` count, and `pieces` whose plugins ask what is
 * done with them; what the one before had is sent.
 */
export function measurePage(path: string, measures: PageMeasure[], pieces = false): void {
  if (now?.path === path) {
    now.measures = measures;
    return;
  }
  tell();
  stopWatching();
  now = measures.length === 0 && !pieces ? null : { path, measures, counts: new Map(), pieces: new Map(), since: performance.now(), depth: depth(), told: false };
  if (now !== null && !listening) {
    listening = true;
    listen();
  }
  if (pieces) {
    watchViews();
  }
}
