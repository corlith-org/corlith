/**
 * Keeping the work (docs/design/page-designer.md, section 6.4): a working copy three seconds
 * after the last change, one request at a time, and publishing. Whatever goes wrong, the work
 * stays in the page and is sent again: by itself when the server could not be reached, when the
 * person is back from signing in, and at the next change when the server refused it.
 */
import type { DesignedComposition } from "../../types/design";
import { SaveError, type DesignBackend, type Published, type SaveFailure } from "./backend";

export type SavePhase = "saved" | "waiting" | "saving" | "publishing";

export interface SaveState {
  phase: SavePhase;
  /** When the server last took the work. */
  savedAt: string | null;
  /** That was a save for everyone, not a draft. */
  forAll: boolean;
  /** Why the last attempt failed; `null` once one succeeds. */
  failure: SaveFailure | null;
  /** Someone saved a newer version of the item since this edit began. */
  conflict: boolean;
  /** The revision publishing goes over. */
  revision: string;
  published: boolean;
}

export const SAVE_AFTER = 3000;
/** Someone who never stops typing is saved all the same. */
export const SAVE_AT_LEAST_EVERY = 20_000;
const TRY_AGAIN_AFTER = [5000, 15_000, 30_000, 60_000];

export class Saver {
  private state: SaveState;
  private readonly listeners = new Set<() => void>();
  private readonly backend: DesignBackend;
  private readonly read: () => { version: number; value: DesignedComposition };
  /** The version of the document the server has. */
  private kept: number;
  private current: number;
  private waitingSince: number | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private busy: Promise<unknown> | null = null;
  private attempts = 0;
  private stopped = false;
  private readonly after: number;

  /** `after`: milliseconds from the last change to its saving. */
  constructor(backend: DesignBackend, read: () => { version: number; value: DesignedComposition }, start: { revision: string; published: boolean; savedAt?: string | null; after?: number }) {
    this.after = start.after ?? SAVE_AFTER;
    this.backend = backend;
    this.read = read;
    this.kept = 0;
    this.current = 0;
    this.state = { phase: "saved", savedAt: start.savedAt ?? null, forAll: false, failure: null, conflict: false, revision: start.revision, published: start.published };
  }

  readonly get = (): SaveState => this.state;
  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(next: Partial<SaveState>): void {
    this.state = { ...this.state, ...next };
    for (const listener of [...this.listeners]) {
      listener();
    }
  }

  /** The page starts from other values than it was opened with (a working copy taken up): nothing is unsaved. */
  begin(version: number): void {
    this.kept = version;
    this.current = version;
  }

  /** Whether the server lacks some of the work. */
  get unsaved(): boolean {
    return this.current !== this.kept;
  }

  /** The document is at `version` now. */
  changed(version: number): void {
    if (version === this.current) {
      return;
    }
    this.current = version;
    const now = Date.now();
    this.waitingSince ??= now;
    if (this.busy === null) {
      if (this.state.phase !== "waiting") {
        this.set({ phase: "waiting" });
      }
      // While the server cannot be reached the pause before the next attempt stands.
      if (this.attempts === 0) {
        this.plan(Math.max(0, Math.min(this.after, this.waitingSince + SAVE_AT_LEAST_EVERY - now)));
      }
    }
  }

  private plan(after: number): void {
    if (this.timer !== null) {
      clearTimeout(this.timer);
    }
    this.timer = setTimeout(() => {
      this.timer = null;
      void this.save();
    }, after);
  }

  /** Save the working copy now, `always` even when nothing changed. Whether the server has all of the work afterwards. */
  async save({ always = false }: { always?: boolean } = {}): Promise<boolean> {
    // Another may have begun by the time this one has waited.
    while (this.busy !== null) {
      await this.busy;
    }
    if (!this.unsaved && this.state.failure !== null) {
      // It was publishing that failed; the work itself is kept.
      this.set({ failure: null });
    }
    if (this.stopped || (!this.unsaved && !always)) {
      return !this.unsaved;
    }
    const { version, value } = this.read();
    this.set({ phase: "saving" });
    await this.attempt(async () => {
      const { saved_at, conflict } = await this.backend.saveDraft(value, this.state.revision, always);
      this.kept = version;
      this.set({ savedAt: saved_at, forAll: false, conflict: conflict || this.state.conflict });
    });
    return !this.unsaved && this.state.failure === null;
  }

  /**
   * Another window has saved a draft since, and the person has chosen. `keep`: what is here takes
   * its place. Else `load` puts the other one here, as a step that can be undone, and gives the
   * version the document has then; `null` when it cannot: then both stay as they are.
   */
  async settle(choice: "keep" | "load", load: (value: DesignedComposition) => number | null): Promise<boolean> {
    while (this.busy !== null) {
      await this.busy;
    }
    let done = false;
    this.set({ phase: "saving" });
    await this.attempt(async () => {
      const { value, saved_at, seen } = await this.backend.other();
      if (choice === "keep") {
        seen();
        const mine = this.read();
        const saved = await this.backend.saveDraft(mine.value, this.state.revision, true);
        this.kept = mine.version;
        this.set({ savedAt: saved.saved_at, forAll: false, conflict: saved.conflict || this.state.conflict });
      } else {
        const version = load(value);
        if (version === null) {
          throw new SaveError({ kind: "elsewhere", unlike: true });
        }
        seen();
        this.kept = version;
        this.current = version;
        this.set({ savedAt: saved_at, forAll: false });
      }
      done = true;
    });
    return done;
  }

  /** Save for everyone. `null` when it failed; the state says why. */
  async publish(published: boolean): Promise<Published | null> {
    // Another may have begun by the time this one has waited.
    while (this.busy !== null) {
      await this.busy;
    }
    const { version, value } = this.read();
    let done: Published | null = null;
    this.set({ phase: "publishing" });
    await this.attempt(async () => {
      done = await this.backend.publish(value, this.state.revision, published);
      this.kept = version;
      this.set({ savedAt: done.saved_at, forAll: true, revision: done.revision_id, published: done.published, conflict: false });
    });
    return done;
  }

  private async attempt(work: () => Promise<void>): Promise<void> {
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
    this.waitingSince = null;
    const publishing = this.state.phase === "publishing";
    const run = work().then(
      () => {
        this.attempts = 0;
        this.set({ failure: null });
      },
      (error: unknown) => {
        if (!(error instanceof SaveError)) {
          throw error;
        }
        this.set(error.failure.kind === "changed" ? { conflict: true, failure: null } : { failure: error.failure });
      },
    );
    this.busy = run.catch(() => undefined);
    try {
      await run;
    } finally {
      this.busy = null;
      const { failure } = this.state;
      this.set({ phase: this.unsaved ? "waiting" : "saved" });
      if (this.unsaved && !this.stopped) {
        if (failure === null) {
          // Changed meanwhile.
          this.waitingSince = Date.now();
          this.plan(this.after);
        } else if (failure.kind === "unreachable") {
          this.plan(TRY_AGAIN_AFTER[Math.min(this.attempts, TRY_AGAIN_AFTER.length - 1)] ?? 60_000);
          this.attempts += 1;
        } else if (publishing) {
          // Publishing was refused; the working copy may still be kept.
          this.plan(this.after);
        }
        // Refused: the next change is sent as usual. Signed out: `retry`, once signed in.
      }
    }
  }

  /** The person is back, perhaps from signing in: what could not be saved is tried again. */
  retry(): void {
    const kind = this.state.failure?.kind;
    if (this.busy === null && (kind === "signed_out" || kind === "unreachable")) {
      this.attempts = 0;
      void this.save();
    }
  }

  stop(): void {
    this.stopped = true;
    if (this.timer !== null) {
      clearTimeout(this.timer);
    }
  }

  /** Undo {@link stop}: an effect of React may be run twice. */
  start(): void {
    this.stopped = false;
    if (this.unsaved && this.busy === null) {
      this.plan(this.after);
    }
  }
}
