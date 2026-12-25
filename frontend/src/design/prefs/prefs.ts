/**
 * How this person likes the editor: kept for the account on the server
 * (`crates/corlith-kernel/src/design/prefs.rs`), so it is the same on every device.
 */
import { createContext, useContext, useSyncExternalStore } from "react";
import { postJson } from "../../lib/stream";

export interface Prefs {
  /** Where the parts and the structure are: before or after the page. */
  side: "start" | "end";
  /** How wide that panel is. */
  width: "narrow" | "usual" | "wide";
  scheme: "system" | "light" | "dark";
  /** Outlines round boxes and columns on the canvas. */
  guides: boolean;
  /** Parts hidden while editing are drawn faintly, not left out. */
  faint: boolean;
  /** Pasted text keeps headings, lists, bold and links without asking. */
  keepFormatting: boolean;
  /** Parts with a star, by the key the add list gives them. */
  favourites: readonly string[];
  /** Groups of the add list that are closed. */
  closed: readonly string[];
}

export const USUAL: Prefs = { side: "start", width: "usual", scheme: "system", guides: false, faint: true, keepFormatting: false, favourites: [], closed: [] };

export interface PrefsPlace {
  read: () => string | null;
  write: (text: string) => void;
}

export const PREFS_URL = "/admin/design/prefs";

/**
 * The account's own place. A change is sent at once, so that a page loaded anew knows it; what
 * changes while one is under way goes after it, together. What cannot be kept lasts for this visit.
 */
export function accountPlace(kept: Readonly<Record<string, unknown>>): PrefsPlace {
  let next: string | null = null;
  let busy = false;
  const send = async () => {
    const text = next;
    next = null;
    if (text !== null) {
      // To the end, also when the page is left meanwhile.
      await postJson(PREFS_URL, { prefs: JSON.parse(text) as unknown }, undefined, true).catch(() => undefined);
    }
  };
  const run = async () => {
    busy = true;
    // Changes made together are one.
    await Promise.resolve();
    while (next !== null) {
      await send();
    }
    busy = false;
  };
  addEventListener("pagehide", () => void send());
  return {
    read: () => JSON.stringify(kept),
    write: (text) => {
      next = text;
      if (!busy) {
        void run();
      }
    },
  };
}

/** What was kept, with the usual value for whatever is missing or not one of the choices. */
export function readPrefs(text: string | null): Prefs {
  let given: unknown;
  try {
    given = JSON.parse(text ?? "null");
  } catch {
    given = null;
  }
  if (typeof given !== "object" || given === null) {
    return USUAL;
  }
  const from = given as Record<string, unknown>;
  const one = <Value extends string>(name: string, choices: readonly Value[], usual: Value) => choices.find((choice) => choice === from[name]) ?? usual;
  const yes = (name: string, usual: boolean) => (typeof from[name] === "boolean" ? from[name] : usual);
  const names = (name: string) => (Array.isArray(from[name]) ? from[name].filter((item): item is string => typeof item === "string").slice(0, 200) : []);
  return {
    side: one("side", ["start", "end"], USUAL.side),
    width: one("width", ["narrow", "usual", "wide"], USUAL.width),
    scheme: one("scheme", ["system", "light", "dark"], USUAL.scheme),
    guides: yes("guides", USUAL.guides),
    faint: yes("faint", USUAL.faint),
    keepFormatting: yes("keepFormatting", USUAL.keepFormatting),
    favourites: names("favourites"),
    closed: names("closed"),
  };
}

export class PrefsStore {
  private now: Prefs;
  private readonly place: PrefsPlace;
  private readonly listeners = new Set<() => void>();

  constructor(place: PrefsPlace) {
    this.place = place;
    this.now = readPrefs(place.read());
  }

  readonly get = (): Prefs => this.now;
  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  set(next: Partial<Prefs>): void {
    this.now = { ...this.now, ...next };
    this.place.write(JSON.stringify(this.now));
    for (const listener of [...this.listeners]) {
      listener();
    }
  }

  /** Put `name` into one of the lists, or take it out. */
  toggle(list: "favourites" | "closed", name: string): void {
    const names = this.now[list];
    this.set({ [list]: names.includes(name) ? names.filter((other) => other !== name) : [...names, name] });
  }
}

const PrefsContext = createContext<PrefsStore | null>(null);
export const PrefsProvider = PrefsContext.Provider;

export function usePrefsStore(): PrefsStore {
  const prefs = useContext(PrefsContext);
  if (prefs === null) {
    throw new Error("no page is being designed here");
  }
  return prefs;
}

export function usePrefs(): Prefs {
  const prefs = usePrefsStore();
  return useSyncExternalStore(prefs.subscribe, prefs.get);
}
