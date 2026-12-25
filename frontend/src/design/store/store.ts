/**
 * The state of the editor, outside React: the document, what is selected, what is being edited
 * and on which device. Components take the one piece they show through the hooks of `hooks.ts`;
 * every change of the document goes through {@link DesignStore.run}.
 */
import type { Command, DesignedComposition, DeviceName, LookState, OwnDesign, Place, StyleTarget } from "../../types/design";
import { newPartId } from "../../lib/composition";
import { apply, isContentOnly, Refused, type Reason } from "./commands";
import { inOrderOfPage, openDocument, outermost, partOf, placeOf, siblingsAt, storedForm, takenIds, withInside, type DesignDocument } from "./document";
import { History, type HistoryStep } from "./history";

export interface EditorState {
  readonly doc: DesignDocument;
  /** The selected parts, in the order of the page; the page itself when there are none. */
  readonly selected: readonly string[];
  /** Where the arrows go on from: one of `selected`. */
  readonly head: string | null;
  /** The part whose text is being edited in place. */
  readonly editing: string | null;
  /** The device looks are set for; `undefined` is the wide screen. */
  readonly device: DeviceName | undefined;
  /** The state looks are set for; `undefined` is the plain look. */
  readonly state: LookState | undefined;
  /** Moving by keys: which parts, and the place they would go to. */
  readonly moving: { ids: readonly string[]; to: Place } | null;
  /** Goes up with every change of the document. */
  readonly version: number;
}

export interface RunOptions {
  /** What the history calls it; the command's own name otherwise. */
  name?: string;
  /** Whether it may join the step before when both set the same thing. */
  joins?: boolean;
  /** Names one drag of a handle: its changes of one setting are one step, however long it takes. */
  gesture?: string;
  /** What is selected afterwards; otherwise what was inserted or moved, or the next part after a removal. */
  select?: readonly string[];
  /** It puts in what this person was let to save before: held to nothing but the page's own limits. */
  own?: boolean;
}

export type RunResult = { done: true } | { done: false; reason: Reason };

type Listener = () => void;

export class DesignStore {
  private now: EditorState;
  private readonly history = new History();
  private readonly listeners = new Set<Listener>();
  private readonly partListeners = new Map<string, Set<Listener>>();
  /** Without `design.use`: only content may change. */
  private readonly contentOnly: boolean;
  private readonly clock: () => number;

  constructor(value: DesignedComposition, { followed = null, contentOnly = false, clock = () => performance.now() }: { followed?: OwnDesign | null; contentOnly?: boolean; clock?: () => number } = {}) {
    this.contentOnly = contentOnly;
    this.clock = clock;
    this.now = { doc: openDocument(value, followed), selected: [], head: null, editing: null, device: undefined, state: undefined, moving: null, version: 0 };
  }

  // Reading ------------------------------------------------------------------------------

  readonly get = (): EditorState => this.now;

  get doc(): DesignDocument {
    return this.now.doc;
  }

  /** The page as it is stored. */
  value(): DesignedComposition {
    return storedForm(this.now.doc);
  }

  get undos(): readonly HistoryStep[] {
    return this.history.undos;
  }

  get redos(): readonly HistoryStep[] {
    return this.history.redos;
  }

  /** Whether structure and looks may change, not only content. */
  get mayDesign(): boolean {
    return !this.contentOnly;
  }

  /** Where the inspector's values go: the selected part on the chosen device and state. */
  target(area = "self"): StyleTarget {
    const { head, state, device } = this.now;
    return { part: head, area, ...(state === undefined ? {} : { state }), ...(device === undefined ? {} : { device }) };
  }

  readonly subscribe = (listener: Listener): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  /** Told only when part `id` itself, its look, its order of parts or its selection changed. */
  readonly subscribePart = (id: string, listener: Listener): (() => void) => {
    const listeners = this.partListeners.get(id) ?? new Set();
    this.partListeners.set(id, listeners);
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
      if (listeners.size === 0 && this.partListeners.get(id) === listeners) {
        this.partListeners.delete(id);
      }
    };
  };

  private set(next: Partial<EditorState>): void {
    const before = this.now;
    this.now = { ...before, ...next };
    const { doc, editing } = this.now;
    if (doc !== before.doc || editing !== before.editing) {
      for (const [id, listeners] of this.partListeners) {
        if (doc.nodes.get(id) !== before.doc.nodes.get(id) || doc.entries.get(id) !== before.doc.entries.get(id) || (editing !== before.editing && (id === editing || id === before.editing))) {
          for (const listener of [...listeners]) {
            listener();
          }
        }
      }
    }
    for (const listener of [...this.listeners]) {
      listener();
    }
  }

  // Changing the document ----------------------------------------------------------------

  /** Do `command` as one step of undo. Nothing changes when it is refused. */
  run(command: Command, { name, joins, gesture, select, own }: RunOptions = {}): RunResult {
    if (this.contentOnly && !own && !isContentOnly(command)) {
      return { done: false, reason: "content_only" };
    }
    const before = this.now.doc;
    try {
      const { doc, reverse } = apply(before, command);
      const chosen = select ?? this.afterwards(command, before, doc);
      this.history.record(command, reverse, name ?? (command.do === "together" ? command.name : command.do), aboutOf(command), this.clock(), joins, gesture);
      this.show(doc, chosen);
      return { done: true };
    } catch (error) {
      if (error instanceof Refused) {
        return { done: false, reason: error.reason };
      }
      throw error;
    }
  }

  undo(): HistoryStep | null {
    return this.history.undo((step) => this.perform(step));
  }

  redo(): HistoryStep | null {
    return this.history.redo((step) => this.perform(step));
  }

  /** The next change is a step of its own (a slider was let go, a text was left). */
  closeStep(): void {
    this.history.close();
  }

  private perform(step: HistoryStep): Command {
    const before = this.now.doc;
    // A page that was over a limit may be returned to.
    const { doc, reverse } = apply(before, step.command, { limits: false });
    this.show(doc, this.afterwards(step.command, before, doc));
    return reverse;
  }

  private show(doc: DesignDocument, chosen: readonly string[]): void {
    const selected = outermost(doc, chosen);
    const { head, editing } = this.now;
    this.set({
      doc,
      selected,
      head: head !== null && selected.includes(head) ? head : (selected.at(-1) ?? null),
      editing: editing !== null && doc.nodes.has(editing) && selected.includes(editing) ? editing : null,
      moving: null,
      version: this.now.version + 1,
    });
  }

  /** What is selected after `command`: what it was about, or the part next to what is gone. */
  private afterwards(command: Command, before: DesignDocument, after: DesignDocument): readonly string[] {
    const { selected } = this.now;
    const about = aboutOf(command);
    const there = about.filter((id) => after.nodes.has(id));
    if (there.length > 0) {
      return there.every((id) => selected.includes(id)) ? selected : there;
    }
    const gone = about.filter((id) => before.nodes.has(id));
    return gone.length > 0 ? nextTo(before, after, gone) : selected;
  }

  /** A new id, not in use on the page. Several asked for in one go all differ. */
  ids(): () => string {
    const taken = takenIds(this.now.doc);
    return () => {
      const id = newPartId(taken);
      taken.add(id);
      return id;
    };
  }

  /** Part `id` with everything in it. */
  part(id: string) {
    return partOf(this.now.doc.nodes, id);
  }

  // Selecting ----------------------------------------------------------------------------

  /** Select `ids`; nothing selects the page. The arrows go on from `head`. */
  select(ids: readonly string[], head?: string): void {
    const selected = outermost(this.now.doc, ids);
    const nextHead = head !== undefined && selected.includes(head) ? head : (selected.at(-1) ?? null);
    const now = this.now;
    if (nextHead === now.head && now.editing === null && now.moving === null && selected.join(" ") === now.selected.join(" ")) {
      return;
    }
    this.history.close();
    this.set({ selected, head: nextHead, editing: null, moving: null });
  }

  /** Add `id` to the selection, or take it out. */
  toggle(id: string): void {
    const { selected } = this.now;
    if (selected.includes(id)) {
      this.select(selected.filter((other) => other !== id));
      return;
    }
    // A part and one inside it are never selected together: the new one stays.
    const inside = new Set(withInside(this.now.doc, id));
    const { doc } = this.now;
    this.select([...selected.filter((other) => !inside.has(other) && !withInside(doc, other).includes(id)), id], id);
  }

  /** The part one step from the head in the order of the page, inside it or around it. */
  neighbour(step: "next" | "previous" | "first" | "last" | "inside" | "around"): string | null {
    const { doc, head } = this.now;
    const all = inOrderOfPage(doc);
    if (step === "first" || (head === null && step === "next")) {
      return all[0] ?? null;
    }
    if (step === "last" || (head === null && step === "previous")) {
      return all.at(-1) ?? null;
    }
    if (head === null) {
      return step === "inside" ? (all[0] ?? null) : null;
    }
    switch (step) {
      case "next":
        return all[all.indexOf(head) + 1] ?? null;
      case "previous":
        return all[all.indexOf(head) - 1] ?? null;
      case "inside":
        return doc.nodes.get(head)?.slots.flat()[0] ?? null;
      case "around":
        return doc.nodes.get(head)?.parent ?? null;
    }
  }

  /** Make the selection one part longer or shorter, among the neighbours of the head. */
  extend(step: "next" | "previous"): string | null {
    const { doc, head, selected } = this.now;
    const place = head === null ? null : placeOf(doc, head);
    if (head === null || place === null) {
      return null;
    }
    const list = siblingsAt(doc, place.parent, place.slot) ?? [];
    const next = list[place.index + (step === "next" ? 1 : -1)];
    if (next === undefined) {
      return null;
    }
    const chosen = selected.filter((id) => list.includes(id));
    this.select(chosen.includes(next) ? chosen.filter((id) => id !== head) : [...chosen, next], next);
    return next;
  }

  // Everything else ----------------------------------------------------------------------

  edit(id: string | null): void {
    if (id === this.now.editing) {
      return;
    }
    this.history.close();
    this.set(id === null ? { editing: null } : { editing: id, selected: [id], head: id, moving: null });
  }

  setDevice(device: DeviceName | undefined): void {
    this.set({ device });
  }

  setState(state: LookState | undefined): void {
    this.set({ state });
  }

  setMoving(moving: EditorState["moving"]): void {
    this.set({ moving });
  }
}

/** The parts a command is about. */
export function aboutOf(command: Command): string[] {
  switch (command.do) {
    case "insert":
      return command.parts.map((part) => part.id);
    case "remove":
    case "move":
      return [...command.ids];
    case "set_content":
    case "set_part":
      return [command.id];
    case "set_style":
      return command.target.part === null ? [] : [command.target.part];
    case "set_page":
    case "set_off":
      return [];
    case "together":
      return [...new Set(command.commands.flatMap(aboutOf))];
  }
}

/** The part to go on from when `gone` are: the next one beside them, the one before, or what held them. */
function nextTo(before: DesignDocument, after: DesignDocument, gone: readonly string[]): string[] {
  const last = outermost(before, gone).at(-1);
  const place = last === undefined ? null : placeOf(before, last);
  if (place === null) {
    return [];
  }
  const list = siblingsAt(before, place.parent, place.slot) ?? [];
  const beside = [...list.slice(place.index + 1), ...list.slice(0, place.index).reverse()].find((id) => after.nodes.has(id));
  const next = beside ?? (place.parent !== null && after.nodes.has(place.parent) ? place.parent : undefined);
  return next === undefined ? [] : [next];
}
