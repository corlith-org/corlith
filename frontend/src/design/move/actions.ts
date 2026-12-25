/**
 * What can be done to a page, with what is said about it: the one way for keys, menus, buttons,
 * dialogs and dragging (docs/design/page-designer.md, D6 and section 7). Nothing here knows how
 * it was asked for.
 */
import { createContext, useContext, useSyncExternalStore } from "react";
import type { Translate } from "../../hooks/useMessages";
import type { Command, DesignedPart, PartDesign, Place } from "../../types/design";
import type { Reason } from "../store/commands";
import { copyOf, moveItem, nudge, placeForNew, placesFor, presentPlace, stepPlace, wrapped, type Nudge, type OfferedPlace, type Step } from "../store/places";
import type { DesignStore, RunOptions } from "../store/store";
import { fullName, placeText, reasonText, shortName, stepText, whereText } from "../store/words";

/** A place in the settings of the selected part: a tab, and a field or property in it. */
export type SettingsTab = "content" | "style" | "more";
export interface SettingsPlace {
  tab: SettingsTab;
  field?: string;
}

export interface ActionsState {
  /** What the live region says. The same words twice are said twice. */
  readonly said: { text: string; count: number };
  /** The menu of the selected parts, at a point of the editor's window. */
  readonly menu: { x: number; y: number } | null;
  /** The dialog "Move to…". */
  readonly movingTo: boolean;
  /** Where the add list puts the next part, when "Add here" chose a place; otherwise in the selected part when it is an empty box, or after it. */
  readonly addAt: Place | null;
  /** The list of keys. */
  readonly keys: boolean;
  /** The dialog "Start from a page". */
  readonly starting: boolean;
  /** Whether there are ready-made pages to start from here. */
  readonly hasStarters: boolean;
  /** The tab of the settings: it stays from part to part, so who sets colours goes on setting colours. */
  readonly tab: SettingsTab;
  /** The field that is to have the focus once it is there; the count makes the same one asked twice. */
  readonly sought: { field: string | undefined; count: number };
  /** Of parts with several lists of parts, by id: the one shown on the canvas, when one was chosen (`OnCanvas.opened`). */
  readonly opened: ReadonlyMap<string, number>;
  /** Whether single letters are commands (criterion 2.1.4 of WCAG). */
  readonly letters: boolean;
}

export type Region = "bar" | "left" | "canvas" | "right" | "foot";

const LETTERS_KEY = "corlith.design.letters";

export class DesignActions {
  readonly store: DesignStore;
  /** The element of the frame that holds the page's parts, while there is a canvas. */
  private canvasRoot: HTMLElement | null = null;
  private readonly t: Translate;
  private now: ActionsState;
  private readonly listeners = new Set<() => void>();
  private places: OfferedPlace[] = [];
  private readonly focusers = new Map<Region | "width", () => void>();
  /** Where focus was when a menu or dialog opened. */
  private back: (() => void) | null = null;

  constructor(store: DesignStore, t: Translate) {
    this.store = store;
    this.t = t;
    let letters = true;
    try {
      letters = window.localStorage.getItem(LETTERS_KEY) !== "off";
    } catch {
      // Storage is off: letters stay on for this visit.
    }
    this.now = { said: { text: "", count: 0 }, menu: null, movingTo: false, addAt: null, keys: false, starting: false, hasStarters: false, tab: "style", sought: { field: undefined, count: 0 }, opened: new Map(), letters };
  }

  get root(): HTMLElement | null {
    return this.canvasRoot;
  }

  setRoot(root: HTMLElement | null): void {
    this.canvasRoot = root;
    // Whoever draws on the canvas from outside it (the site's styles) hears that it is there.
    this.set({});
  }

  readonly get = (): ActionsState => this.now;
  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(next: Partial<ActionsState>): void {
    this.now = { ...this.now, ...next };
    for (const listener of [...this.listeners]) {
      listener();
    }
  }

  say(text: string): void {
    this.set({ said: { text, count: this.now.said.count + 1 } });
  }

  // Focus --------------------------------------------------------------------------------

  /** A panel says how it takes focus (F6, and after something was added or moved). */
  onFocus(region: Region | "width", focus: () => void): () => void {
    this.focusers.set(region, focus);
    return () => {
      if (this.focusers.get(region) === focus) {
        this.focusers.delete(region);
      }
    };
  }

  private opens: ((region: Region) => void) | null = null;

  /** `open` brings out a panel that is closed on a small screen, before it takes the focus. */
  onOpen(open: (region: Region) => void): () => void {
    this.opens = open;
    return () => {
      this.opens = null;
    };
  }

  focus(region: Region | "width"): void {
    if (region !== "width") {
      this.opens?.(region);
    }
    this.focusers.get(region)?.();
  }

  /** F6 and Shift+F6: to the next panel that is shown. */
  focusNext(from: Region | null, backwards: boolean): void {
    const order: Region[] = ["bar", "left", "canvas", "right", "foot"];
    const shown = order.filter((region) => this.focusers.has(region));
    const at = from === null ? -1 : shown.indexOf(from);
    const next = shown[(at + (backwards ? Math.max(shown.length - 1, 0) : 1) + shown.length) % shown.length];
    if (next !== undefined) {
      this.focus(next);
    }
  }

  chooseTab(tab: SettingsTab): void {
    this.set({ tab });
  }

  /** Bring out a setting of the selected part and give it the focus. */
  showSettings({ tab, field }: SettingsPlace): void {
    this.opens?.("right");
    this.set({ tab, sought: { field, count: this.now.sought.count + 1 } });
  }

  /** Show list `slot` of part `id` on the canvas; -1 for none. */
  open(id: string, slot: number): void {
    if (this.now.opened.get(id) !== slot) {
      this.set({ opened: new Map(this.now.opened).set(id, slot) });
    }
  }

  /** Open every tab, panel or side that `id` is in. */
  reveal(id: string): void {
    const { nodes } = this.store.doc;
    for (let node = nodes.get(id); node?.parent != null; node = nodes.get(node.parent)) {
      this.open(node.parent, node.slot);
    }
  }

  // Changes ------------------------------------------------------------------------------

  /** Do `command`; a refusal is said, with why. */
  run(command: Command, options?: RunOptions): boolean {
    const result = this.store.run(command, options);
    if (!result.done) {
      this.refuse(result.reason);
    }
    return result.done;
  }

  refuse(reason: Reason): void {
    this.say(reasonText(this.t, reason));
  }

  /** What the selected parts are called together. */
  private named(ids: readonly string[]): string {
    const only = ids[0];
    return ids.length === 1 && only !== undefined ? shortName(this.t, this.store.doc, only) : this.t("admin-design-parts-count", { count: ids.length });
  }

  /** Add `part` at `place`, at the place "Add here" chose, in the selected part when it is an empty box, or after it. */
  /** The look new parts of a kind start with on this site; the editor gives it. */
  usualLook: (kind: DesignedPart["kind"]) => Pick<PartDesign, "shared" | "styles"> = () => ({});

  add(part: DesignedPart, place?: Place): boolean {
    const { doc, head } = this.store.get();
    const at = place ?? this.now.addAt ?? placeForNew(doc, head ?? undefined);
    const text = placeText(this.t, doc, at);
    const look = this.usualLook(part.kind);
    if (!this.run({ do: "insert", place: at, parts: [part], design: Object.keys(look).length === 0 ? {} : { [part.id]: look } }, { select: [part.id] })) {
      return false;
    }
    this.set({ addAt: null });
    this.say(this.t("admin-design-said-added", { name: shortName(this.t, this.store.doc, part.id), place: text }));
    return true;
  }

  /** Open the add list for a place, beside the selected part or inside it. The list takes the focus once it is shown. */
  addHere(place: Place): void {
    this.set({ addAt: place, menu: null });
    this.say(this.t("admin-design-said-add-here", { place: placeText(this.t, this.store.doc, place) }));
  }

  /** The editor says whether ready-made pages can be put in. */
  offerStarters(hasStarters: boolean): void {
    if (this.now.hasStarters !== hasStarters) {
      this.set({ hasStarters });
    }
  }

  /** Open or close "Start from a page". */
  startFromPage(starting: boolean): void {
    this.set({ starting });
  }

  stopAddingHere(): void {
    this.set({ addAt: null });
  }

  move(ids: readonly string[], to: Place): boolean {
    const { doc } = this.store;
    const from = presentPlace(doc, ids);
    const name = this.named(ids);
    if (from !== null && from.parent === to.parent && from.slot === to.slot && from.index === to.index && ids.length === 1) {
      this.say(this.t("admin-design-said-stays", { name }));
      return false;
    }
    const text = placeText(this.t, doc, to, ids);
    if (!this.run({ do: "move", ids: [...ids], to })) {
      return false;
    }
    this.say(this.t("admin-design-said-moved", { name, place: text }));
    return true;
  }

  /** One step among its neighbours, into or out of a box. */
  nudge(way: Nudge): void {
    const { doc, selected } = this.store.get();
    const command = nudge(doc, selected, way);
    if (command === null) {
      this.say(this.t("admin-design-said-no-place"));
    } else if (typeof command === "string") {
      this.refuse(command);
    } else if (command.do === "move") {
      this.move(command.ids, command.to);
    }
  }

  remove(): void {
    const { selected } = this.store.get();
    if (selected.length === 0) {
      return;
    }
    const name = this.named(selected);
    if (this.run({ do: "remove", ids: [...selected] })) {
      const { head, doc } = this.store.get();
      this.say(head === null ? this.t("admin-design-said-removed", { name }) : this.t("admin-design-said-removed-now", { name, next: fullName(this.t, doc, head) }));
    }
  }

  duplicate(): void {
    const { doc, selected } = this.store.get();
    const command = copyOf(doc, selected, this.store.ids(), (id) => this.store.part(id));
    if (command === null) {
      return;
    }
    const name = this.named(selected);
    if (this.run(command, { name: "duplicate" })) {
      this.say(this.t("admin-design-said-duplicated", { name }));
    }
  }

  /** Put the selected parts in a new box together. */
  wrap(): void {
    const { doc, selected } = this.store.get();
    const box = this.store.ids()();
    const command = wrapped(doc, selected, box);
    const name = this.named(selected);
    if (command !== null && this.run(command, { select: [box] })) {
      this.say(this.t("admin-design-said-wrapped", { name }));
    }
  }

  /** Put a column, tab, slide or panel at another place among the others. */
  moveItem(id: string, from: number, to: number, title: string): void {
    const command = moveItem(this.store.doc, id, from, to);
    const count = this.store.doc.nodes.get(id)?.slots.length ?? 0;
    if (command !== null && this.run(command, { name: "reorder", joins: false, select: [id] })) {
      this.say(this.t("admin-design-said-item-moved", { name: title, number: to + 1, count }));
    }
  }

  undo(): void {
    const step = this.store.undo();
    this.say(step === null ? this.t("admin-design-said-nothing-to-undo") : this.t("admin-design-said-undone", { step: stepText(this.t, step.name) }));
  }

  redo(): void {
    const step = this.store.redo();
    this.say(step === null ? this.t("admin-design-said-nothing-to-redo") : this.t("admin-design-said-redone", { step: stepText(this.t, step.name) }));
  }

  // Selecting ----------------------------------------------------------------------------

  /** Select one part and say where it is. */
  choose(id: string | null): void {
    if (id === null) {
      return;
    }
    this.store.select([id]);
    const { doc } = this.store;
    this.say(this.t("admin-design-said-selected", { name: fullName(this.t, doc, id), where: whereText(this.t, doc, id) }));
  }

  extend(step: "next" | "previous"): void {
    if (this.store.extend(step) !== null) {
      this.sayCount();
    }
  }

  toggle(id: string): void {
    this.store.toggle(id);
    this.sayCount();
  }

  chooseAll(ids: readonly string[]): void {
    this.store.select(ids);
    this.sayCount();
  }

  private sayCount(): void {
    this.say(this.t("admin-design-said-count", { count: this.store.get().selected.length }));
  }

  /** Out of the text, the move, or the part: one level up each time. */
  escape(): void {
    const { editing, moving, head } = this.store.get();
    if (moving !== null) {
      this.cancelMoving();
    } else if (editing !== null) {
      this.store.edit(null);
    } else if (head !== null) {
      const around = this.store.neighbour("around");
      if (around === null) {
        this.store.select([]);
        this.say(this.t("admin-design-said-page"));
      } else {
        this.choose(around);
      }
    }
  }

  // Moving by keys -----------------------------------------------------------------------

  startMoving(): void {
    const { doc, selected } = this.store.get();
    if (!this.store.mayDesign) {
      this.refuse("content_only");
      return;
    }
    const from = presentPlace(doc, selected);
    if (from === null) {
      return;
    }
    this.places = placesFor(doc, selected);
    this.set({ menu: null });
    this.store.setMoving({ ids: selected, to: from });
    this.say(this.t("admin-design-said-moving", { name: this.named(selected), place: placeText(this.t, doc, from, selected) }));
  }

  stepMoving(step: Step): void {
    const { doc, moving } = this.store.get();
    if (moving === null) {
      return;
    }
    const { place, passed } = stepPlace(this.places, moving.to, step, doc);
    const why = passed.map((reason) => reasonText(this.t, reason)).join(" ");
    if (place === null) {
      this.say(this.t("admin-design-said-no-further", { why }));
      return;
    }
    const to = { parent: place.parent, slot: place.slot, index: place.index };
    this.store.setMoving({ ...moving, to });
    const text = placeText(this.t, doc, to, moving.ids);
    this.say(why === "" ? this.t("admin-design-said-place", { place: text }) : this.t("admin-design-said-place-passed", { place: text, why }));
  }

  putDown(): void {
    const { moving } = this.store.get();
    if (moving !== null) {
      this.store.setMoving(null);
      this.move(moving.ids, moving.to);
    }
  }

  cancelMoving(): void {
    const { moving } = this.store.get();
    if (moving !== null) {
      this.store.setMoving(null);
      this.say(this.t("admin-design-said-put-back", { name: this.named(moving.ids) }));
    }
  }

  // Menus and dialogs --------------------------------------------------------------------

  openMenu(at: { x: number; y: number }, back: () => void): void {
    if (this.store.get().head !== null) {
      this.back = back;
      this.set({ menu: at });
    }
  }

  /** Close the menu; focus goes where it was, unless what was chosen put it elsewhere. */
  closeMenu(restore = true): void {
    if (this.now.menu !== null) {
      this.set({ menu: null });
      if (restore) {
        this.back?.();
      }
    }
  }

  openMoveTo(): void {
    if (this.store.mayDesign && this.store.get().selected.length > 0) {
      this.set({ movingTo: true, menu: null });
    } else if (!this.store.mayDesign) {
      this.refuse("content_only");
    }
  }

  closeMoveTo(): void {
    this.set({ movingTo: false });
    (this.back ?? (() => { this.focus("canvas"); }))();
  }

  showKeys(open: boolean): void {
    this.set({ keys: open });
  }

  setLetters(letters: boolean): void {
    this.set({ letters });
    try {
      window.localStorage.setItem(LETTERS_KEY, letters ? "on" : "off");
    } catch {
      // Kept for this visit only.
    }
  }
}

const ActionsContext = createContext<DesignActions | null>(null);
export const DesignActionsProvider = ActionsContext.Provider;

export function useDesignActions(): DesignActions {
  const actions = useContext(ActionsContext);
  if (actions === null) {
    throw new Error("no page is being designed here");
  }
  return actions;
}

export function useActionsState<T>(choose: (state: ActionsState) => T): T {
  const actions = useDesignActions();
  return useSyncExternalStore(actions.subscribe, () => choose(actions.get()));
}
