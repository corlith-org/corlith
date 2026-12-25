/**
 * What the editor does with what the site keeps: lists it, puts it in, keeps, renames and removes,
 * and takes it out to a file or in from one. One for each edit, outside React like the clipboard's.
 */
import type { Translate } from "../../hooks/useMessages";
import type { DesignedKind, PartDesign, Place } from "../../types/design";
import type { ClipboardDesk } from "../clipboard/desk";
import type { CopiedParts } from "../clipboard/parts";
import { remember } from "../library/pages";
import type { DesignActions } from "../move/actions";
import { whyNot, type NewOwn, type Own, type OwnBackend, type OwnHeld } from "./backend";
import { download, fileName, MOST_BYTES, read, written } from "./file";

/** One of a file, as it would come to this site. */
export interface Incoming {
  own: NewOwn;
  /** What of it this site cannot have, in words. */
  left: readonly string[];
}

export interface OwnState {
  /** `null` until they are here. */
  list: readonly Own[] | null;
  problem: string | null;
  busy: boolean;
  /** What a file holds, until it is decided. */
  incoming: { starters: readonly Incoming[]; skipped: number } | null;
}

export class OwnDesk {
  private readonly actions: DesignActions;
  private readonly clipboard: ClipboardDesk;
  private readonly t: Translate;
  private readonly backend: OwnBackend;
  private readonly held = new Map<string, Promise<OwnHeld>>();
  private readonly looks: Map<string, unknown>;
  private readonly origin: string;
  private asked = false;
  private now: OwnState = { list: null, problem: null, busy: false, incoming: null };
  private readonly listeners = new Set<() => void>();

  constructor(actions: DesignActions, clipboard: ClipboardDesk, t: Translate, backend: OwnBackend, defaults: Readonly<Record<string, unknown>>, origin: string) {
    this.actions = actions;
    this.clipboard = clipboard;
    this.t = t;
    this.backend = backend;
    this.looks = new Map(Object.entries(defaults));
    this.origin = origin;
    actions.usualLook = (kind) => this.usualLook(kind);
  }

  readonly get = (): OwnState => this.now;
  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };
  private set(next: Partial<OwnState>): void {
    this.now = { ...this.now, ...next };
    this.listeners.forEach((listener) => { listener(); });
  }

  /** Bring the list, once: it is asked for where it is shown. */
  look(): void {
    if (!this.asked) {
      this.asked = true;
      void this.again();
    }
  }

  async again(): Promise<void> {
    this.set({ problem: null });
    try {
      this.set({ list: await this.backend.list() });
    } catch (error) {
      this.asked = false;
      this.set({ problem: whyNot(error) });
    }
  }

  /** What `id` holds; asked for once. */
  readonly one = (id: string): Promise<OwnHeld> => {
    const known = this.held.get(id);
    if (known !== undefined) {
      return known;
    }
    const held = this.backend.one(id);
    this.held.set(id, held);
    held.catch(() => { this.held.delete(id); });
    return held;
  };

  /** `work`, with nothing else beside it; `false` when it was refused, which is said. */
  private async alone(work: () => Promise<void>): Promise<boolean> {
    if (this.now.busy) {
      return false;
    }
    this.set({ busy: true, problem: null });
    try {
      await work();
      return true;
    } catch (error) {
      const problem = whyNot(error);
      this.set({ problem });
      this.actions.say(problem);
      return false;
    } finally {
      this.set({ busy: false });
    }
  }

  async put(own: Own, options: { place?: Place; styled?: boolean; replace?: boolean } = {}): Promise<boolean> {
    let done = false;
    await this.alone(async () => {
      const { value, files } = await this.one(own.id);
      // The canvas draws only files it has seen.
      remember(Object.values(files));
      done = this.clipboard.putKept(value, own.name, options);
    });
    return done;
  }

  // Keeping ------------------------------------------------------------------------------

  /** What would be kept now: the selected parts, or all of the page. */
  private taken(use: "section" | "page"): CopiedParts | null {
    if (use === "page") {
      return this.clipboard.copiedPage();
    }
    const text = this.clipboard.copied();
    return text === null ? null : (JSON.parse(text) as CopiedParts);
  }

  keep(use: "section" | "page", name: string, category: string): Promise<boolean> {
    return this.alone(async () => {
      const value = this.taken(use);
      if (value !== null) {
        const own = await this.backend.keep({ for: use, name, category, value });
        this.set({ list: this.now.list === null ? null : [...this.now.list, own] });
        this.actions.say(this.t("admin-design-own-kept", { name: own.name }));
      }
    });
  }

  rename(own: Own, name: string, category: string): Promise<boolean> {
    return this.alone(async () => {
      const next = await this.backend.rename(own.id, name, category);
      this.held.delete(own.id);
      this.set({ list: (this.now.list ?? []).map((one) => (one.id === own.id ? next : one)) });
      this.actions.say(this.t("admin-design-own-renamed", { name: next.name }));
    });
  }

  remove(own: Own): Promise<boolean> {
    return this.alone(async () => {
      await this.backend.remove(own.id);
      this.held.delete(own.id);
      this.set({ list: (this.now.list ?? []).filter(({ id }) => id !== own.id) });
      this.actions.say(this.t("admin-design-own-removed", { name: own.name }));
    });
  }

  // The usual look -----------------------------------------------------------------------

  usualLook(kind: DesignedKind): Pick<PartDesign, "shared" | "styles"> {
    return this.looks.has(kind) ? this.clipboard.lookFor(this.looks.get(kind), kind) : {};
  }

  hasUsual(kind: DesignedKind): boolean {
    return this.looks.has(kind);
  }

  /** New parts of the selected one's kind look like it from now on, on every page that is designed. */
  keepLook(kind: DesignedKind, kindName: string): Promise<boolean> {
    return this.alone(async () => {
      const text = this.clipboard.copiedLook();
      if (text !== null) {
        const value: unknown = JSON.parse(text);
        await this.backend.keep({ for: "default", name: kind, category: "", value });
        this.looks.set(kind, value);
        this.actions.say(this.t("admin-design-own-look-kept", { kind: kindName }));
      }
    });
  }

  forgetLook(kind: DesignedKind, kindName: string): Promise<boolean> {
    return this.alone(async () => {
      const kept = (await this.backend.list()).find((own) => own.for === "default" && own.name === kind);
      if (kept !== undefined) {
        await this.backend.remove(kept.id);
      }
      this.looks.delete(kind);
      this.actions.say(this.t("admin-design-own-look-gone", { kind: kindName }));
    });
  }

  // Files --------------------------------------------------------------------------------

  takeOut(some: readonly Own[]): Promise<boolean> {
    return this.alone(async () => {
      const starters: NewOwn[] = [];
      for (const { id, name, category, for: use } of some) {
        starters.push({ for: use, name, category, value: (await this.one(id)).value });
      }
      download(fileName(some.map(({ name }) => name)), written(this.origin, starters));
      this.actions.say(this.t("admin-design-own-taken-out", { count: some.length }));
    });
  }

  /** Read a file and show what of it can come; nothing is kept yet. */
  async readFile(file: File): Promise<void> {
    const refuse = (id: string) => {
      const problem = this.t(id);
      this.set({ problem, incoming: null });
      this.actions.say(problem);
    };
    if (file.size > MOST_BYTES) {
      refuse("admin-design-own-file-large");
      return;
    }
    const held = read(await file.text(), file.name.replace(/(\.corlith)?\.json$/i, "").slice(0, 80));
    if (held === null || held === "newer") {
      refuse(held === null ? "admin-design-own-file-none" : "admin-design-said-paste-newer");
      return;
    }
    let { skipped } = held;
    const starters = held.starters.flatMap((own): Incoming[] => {
      const checked = this.clipboard.checked(own.value, held.site);
      skipped += checked === null ? 1 : 0;
      return checked === null ? [] : [{ own: { ...own, value: checked.value }, left: checked.left }];
    });
    if (starters.length === 0) {
      refuse("admin-design-own-file-none");
      return;
    }
    this.set({ incoming: { starters, skipped }, problem: null });
  }

  refuseFile(): void {
    this.set({ incoming: null });
  }

  /** Keep what the file holds. One that is refused stops it; those before it are there. */
  async takeIn(): Promise<boolean> {
    const { incoming } = this.now;
    if (incoming === null) {
      return false;
    }
    let count = 0;
    const done = await this.alone(async () => {
      for (const { own } of incoming.starters) {
        const kept = await this.backend.keep(own);
        count += 1;
        this.set({ list: [...(this.now.list ?? []), kept] });
      }
    });
    const rest = incoming.starters.slice(count);
    this.set({ incoming: rest.length === 0 ? null : { ...incoming, starters: rest } });
    if (done) {
      this.actions.say(this.t("admin-design-own-taken-in", { count }));
    }
    return done;
  }
}
