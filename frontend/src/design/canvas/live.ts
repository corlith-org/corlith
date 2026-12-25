/**
 * What the parts that show the site's own content (listings, menus, terms and the like) show **a
 * visitor**, for the canvas. Asked of the server for several parts at once and at most once a
 * second, and kept by what was chosen: a part that is moved, copied or brought back by undo needs
 * no asking.
 */
import { createContext, useContext, useEffect, useSyncExternalStore } from "react";
import type { DesignedPart, LiveKind, ShownLive } from "../../types/design";

export interface LiveAnswer {
  parts: ReadonlyMap<string, ShownLive>;
  /** Those the server had no room for this time (its budget for one page): to be asked for again. */
  later?: readonly string[];
  /** Sheets of designed items among what is shown. */
  sheets: readonly string[];
}
type Ask = (parts: readonly DesignedPart[]) => Promise<LiveAnswer>;

const LIVE: ReadonlySet<string> = new Set<LiveKind>(["listing", "menu", "terms", "search", "trail", "site", "item", "piece"]);
export const isLive = (part: DesignedPart): part is Extract<DesignedPart, { kind: LiveKind }> => LIVE.has(part.kind);

/** `null`: there is nothing to show. */
type Known = ShownLive | null;
/** The server takes this many at once (`MAX_LIVE` of `design/live.rs`). */
const AT_ONCE = 60;
const SOON = 60;
const BETWEEN = 1000;
const AGAIN = 5000;

/** What was chosen, whatever the part's id is. */
export const keyOf = (part: DesignedPart) => JSON.stringify(part, (name, value: unknown) => (name === "id" ? undefined : value));

export class LiveParts {
  private readonly known = new Map<string, Known>();
  private readonly wanted = new Map<string, DesignedPart>();
  private readonly listeners = new Set<() => void>();
  private timer: ReturnType<typeof setTimeout> | undefined;
  private asking = false;
  private last = 0;
  private linked: readonly string[] = [];

  constructor(
    private readonly ask: Ask,
  ) {}

  /** `undefined` until the server has said. */
  readonly get = (key: string): Known | undefined => this.known.get(key);

  /** The sheets of designed items among what is shown; the same list until there are more. */
  readonly sheets = (): readonly string[] => this.linked;

  want(key: string, part: DesignedPart): void {
    if (!this.known.has(key) && !this.wanted.has(key)) {
      this.wanted.set(key, part);
      this.later(Math.max(SOON, this.last + BETWEEN - Date.now()));
    }
  }

  /** Nobody shows it any more: what is typed on the way to a value is not asked for. */
  leave(key: string): void {
    this.wanted.delete(key);
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  private later(wait: number): void {
    if (!this.asking && this.timer === undefined) {
      this.timer = setTimeout(() => {
        this.timer = undefined;
        void this.send();
      }, wait);
    }
  }

  private async send(): Promise<void> {
    const asked = [...this.wanted].slice(0, AT_ONCE);
    if (asked.length === 0) {
      return;
    }
    this.asking = true;
    this.last = Date.now();
    let wait = BETWEEN;
    try {
      const { parts, later = [], sheets } = await this.ask(asked.map(([, part], index) => ({ ...part, id: `p${index}` })));
      const more = sheets.filter((sheet) => !this.linked.includes(sheet));
      if (more.length > 0) {
        this.linked = [...this.linked, ...more];
      }
      asked.forEach(([key], index) => {
        if (later.includes(`p${index}`)) {
          return;
        }
        this.wanted.delete(key);
        this.known.set(key, parts.get(`p${index}`) ?? null);
      });
      this.listeners.forEach((listener) => {
        listener();
      });
    } catch {
      // Not reached, or signed out, which saving says: asked again while someone looks at it.
      wait = AGAIN;
    }
    this.asking = false;
    if (this.wanted.size > 0) {
      this.later(wait);
    }
  }
}

const LiveContext = createContext(new LiveParts(() => new Promise<LiveAnswer>(() => undefined)));
export const LivePartsProvider = LiveContext.Provider;

/** What the live parts of the page show, for whoever looks at all of them. */
export const useLiveParts = (): LiveParts => useContext(LiveContext);

export function useLiveSheets(): readonly string[] {
  const live = useContext(LiveContext);
  return useSyncExternalStore(live.subscribe, live.sheets);
}

/** What `part` shows a visitor: `undefined` while it is asked for, or for a part of another kind; `null` for nothing. */
export function useLive(part: DesignedPart): Known | undefined {
  const live = useContext(LiveContext);
  const key = isLive(part) ? keyOf(part) : null;
  const shown = useSyncExternalStore(live.subscribe, () => (key === null ? undefined : live.get(key)));
  useEffect(() => {
    if (key === null) {
      return;
    }
    live.want(key, part);
    return () => {
      live.leave(key);
    };
    // What was chosen is the key; another object that says the same is not asked for again.
  }, [live, key]); // eslint-disable-line react-hooks/exhaustive-deps
  return shown;
}
