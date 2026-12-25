/**
 * Parts put out of the way while editing. This is no change of the page: visitors see them, it is
 * not saved, and the foot of the editor says so for as long as there are any.
 */
import { createContext, useContext, useSyncExternalStore } from "react";
import { LiveSheet } from "../canvas/frame";

const NONE: ReadonlySet<string> = new Set();

export class HiddenParts {
  private now: ReadonlySet<string> = NONE;
  private faint = true;
  private guides = false;
  private sheet: LiveSheet | null = null;
  private readonly listeners = new Set<() => void>();

  readonly get = (): ReadonlySet<string> => this.now;
  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  /** Hide `ids`, or show them again when all of them are hidden. Whether they are hidden now. */
  toggle(ids: readonly string[]): boolean {
    const hide = ids.some((id) => !this.now.has(id));
    const next = new Set(this.now);
    for (const id of ids) {
      if (hide) {
        next.add(id);
      } else {
        next.delete(id);
      }
    }
    this.now = next;
    this.changed();
    return hide;
  }

  showAll(): void {
    this.now = NONE;
    this.changed();
  }

  /** The canvas has a (new) document to draw in. */
  attach(doc: Document): void {
    this.sheet = new LiveSheet(doc);
    this.draw();
  }

  /** How hidden parts are drawn, and whether boxes have an outline. */
  look({ faint, guides }: { faint: boolean; guides: boolean }): void {
    this.faint = faint;
    this.guides = guides;
    this.draw();
  }

  private changed(): void {
    this.draw();
    for (const listener of [...this.listeners]) {
      listener();
    }
  }

  private draw(): void {
    // Ids are letters, digits, `_` and `-` alone: the model has no others.
    const which = [...this.now].map((id) => `[data-part="${id}"]`).join(",");
    this.sheet?.set("hidden", which === "" ? "" : `${which}{${this.faint ? "opacity:.2" : "display:none"}!important}`);
    this.sheet?.set("guides", this.guides ? "[data-part]:has([data-part],[data-empty]),.composition__column{outline:1px dashed rgb(95 107 122/.7);outline-offset:-1px}" : "");
  }
}

const HiddenContext = createContext<HiddenParts | null>(null);
export const HiddenProvider = HiddenContext.Provider;

export function useHiddenParts(): HiddenParts {
  const hidden = useContext(HiddenContext);
  if (hidden === null) {
    throw new Error("no page is being designed here");
  }
  return hidden;
}

/** The ids hidden while editing. */
export function useHidden(): ReadonlySet<string> {
  const hidden = useHiddenParts();
  return useSyncExternalStore(hidden.subscribe, hidden.get);
}
