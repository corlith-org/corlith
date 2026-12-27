/**
 * What a visitor made of the demo's page, kept in their own browser and nowhere else, so that a page
 * loaded anew has it again. What is read back is checked like a page of a site's history: a copy of an
 * older demo, or one that something else wrote, is left out.
 */
import type { DesignedComposition } from "../../types/design";
import { MOST_PAGE_BYTES } from "../problems/PageWeight";
import { readVersion } from "../history/revisions";

export const KEPT_AS = "corlith.page-designer.demo";
/** Raised when an older copy cannot be opened any more. */
const FORM = 1;

export interface Kept {
  value: DesignedComposition;
  saved_at: string;
}

type Place = Pick<Storage, "getItem" | "setItem" | "removeItem">;

/** The browser's own storage; `null` where the visitor allows none, which some browsers say by throwing. */
function browsersOwn(): Place | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

export class Keeper {
  private readonly place: Place | null;
  private readonly listeners = new Set<() => void>();
  /** After "Start again" nothing is written any more: the page is about to be loaded anew. */
  private over = false;
  private able = true;

  constructor(place: Place | null = browsersOwn()) {
    this.place = place;
    this.able = place !== null;
  }

  /** Whether the last attempt to keep something went well. */
  readonly works = (): boolean => this.able;
  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  read(): Kept | null {
    try {
      const text = this.place?.getItem(KEPT_AS) ?? null;
      if (text === null || text.length > MOST_PAGE_BYTES) {
        return null;
      }
      const { form, value, saved_at } = JSON.parse(text) as Record<string, unknown>;
      return form === FORM && typeof saved_at === "string" && !Number.isNaN(Date.parse(saved_at)) ? { value: readVersion({ value }).value, saved_at } : null;
    } catch {
      return null;
    }
  }

  write(value: DesignedComposition): Kept {
    const kept = { value, saved_at: new Date().toISOString() };
    if (!this.over) {
      let able = false;
      try {
        this.place?.setItem(KEPT_AS, JSON.stringify({ form: FORM, ...kept }));
        able = this.place !== null;
      } catch {
        // Full, or not allowed: the work stays in the page, and the bar says so.
      }
      if (able !== this.able) {
        this.able = able;
        this.listeners.forEach((listener) => { listener(); });
      }
    }
    return kept;
  }

  /** Forget it for good. */
  forget(): void {
    this.over = true;
    try {
      this.place?.removeItem(KEPT_AS);
    } catch {
      // Then there is nothing to forget either.
    }
  }
}
