/**
 * The site's styles while they are edited: a document of their own, with their own undo list and
 * their own saving, because they change every page and need another permission than the page.
 */
import { createContext, useContext, useSyncExternalStore } from "react";
import type { SiteStyles } from "../../types/design";
import { JOIN_WITHIN, MOST_STEPS } from "../store/history";
import type { SiteStylesBackend } from "./backend";

export interface SiteState {
  readonly value: SiteStyles;
  /** As the server has it. */
  readonly saved: SiteStyles;
  readonly saving: boolean;
  /** Why the last save failed. */
  readonly problem: string | null;
}

export class SiteStore {
  private now: SiteState;
  private readonly backend: SiteStylesBackend;
  private readonly clock: () => number;
  private readonly listeners = new Set<() => void>();
  private back: SiteStyles[] = [];
  private forth: SiteStyles[] = [];
  private open: { setting: string; at: number; gesture: string | undefined } | null = null;

  constructor(value: SiteStyles, backend: SiteStylesBackend, clock: () => number = () => performance.now()) {
    this.now = { value, saved: value, saving: false, problem: null };
    this.backend = backend;
    this.clock = clock;
  }

  readonly get = (): SiteState => this.now;
  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(next: Partial<SiteState>): void {
    this.now = { ...this.now, ...next };
    for (const listener of [...this.listeners]) {
      listener();
    }
  }

  get unsaved(): boolean {
    return this.now.value !== this.now.saved;
  }

  get canUndo(): boolean {
    return this.back.length > 0;
  }

  get canRedo(): boolean {
    return this.forth.length > 0;
  }

  /** `setting` names what is changed: changes of one setting in one `gesture`, or close together, are one step. */
  change(change: (value: SiteStyles) => SiteStyles, setting: string, gesture?: string): void {
    const at = this.clock();
    const joins = this.open !== null && this.open.setting === setting && this.back.length > 0 && (gesture === undefined ? at - this.open.at < JOIN_WITHIN : gesture === this.open.gesture);
    if (!joins) {
      this.back = [...this.back, this.now.value].slice(-MOST_STEPS);
    }
    this.forth = [];
    this.open = { setting, at, gesture };
    this.set({ value: change(this.now.value), problem: null });
  }

  readonly closeStep = (): void => {
    this.open = null;
  };

  undo(): void {
    const value = this.back.at(-1);
    if (value !== undefined) {
      this.back = this.back.slice(0, -1);
      this.forth = [...this.forth, this.now.value];
      this.open = null;
      this.set({ value, problem: null });
    }
  }

  redo(): void {
    const value = this.forth.at(-1);
    if (value !== undefined) {
      this.forth = this.forth.slice(0, -1);
      this.back = [...this.back, this.now.value];
      this.open = null;
      this.set({ value, problem: null });
    }
  }

  /** Give up what is not saved. */
  forget(): void {
    this.back = [];
    this.forth = [];
    this.open = null;
    this.set({ value: this.now.saved, problem: null });
  }

  /** Save for the whole site. Whether it is saved now; if not, `problem` says why and nothing is lost. */
  async save(): Promise<boolean> {
    const { value, saved, saving } = this.now;
    if (saving) {
      return false;
    }
    this.open = null;
    this.set({ saving: true, problem: null });
    const answer = await this.backend.save(value, saved);
    this.set(answer.done ? { saving: false, saved: value } : { saving: false, problem: answer.problem });
    return answer.done;
  }
}

const Context = createContext<SiteStore | null>(null);
export const SiteStoreProvider = Context.Provider;

export function useSiteStore(): SiteStore {
  const store = useContext(Context);
  if (store === null) {
    throw new Error("no site styles are being edited here");
  }
  return store;
}

export function useSite<T>(choose: (state: SiteState) => T): T {
  const store = useSiteStore();
  return useSyncExternalStore(store.subscribe, () => choose(store.get()));
}

/** A name the server takes, made of a title and used by nobody in `taken`. */
export function newName(title: string, taken: readonly string[]): string {
  const base = title.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().replace(/[^a-z0-9]+/g, "_").replace(/^[^a-z]+|_+$/g, "").slice(0, 28) || "own";
  let name = base;
  for (let number = 2; taken.includes(name); number += 1) {
    name = `${base}_${number}`;
  }
  return name;
}
