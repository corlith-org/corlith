/**
 * The eight changes of a document, and several as one (docs/design/page-designer.md, 6.2).
 * `apply` is pure: it gives the changed document and the command that undoes the change exactly,
 * to the byte of what is stored. Menus, keys, dragging, paste, undo and tests use nothing else.
 *
 * What the server decides (which kinds a site offers, bounds of values) is not checked here. What
 * would break the tree always is; the limits of a design are checked unless `limits: false`,
 * which is how undo returns to a page that was already over one.
 */
import { TABLE } from "../compile/compile";
import type { AreaStyles, Command, DesignedPart, Look, PageDesign, PartDesign, PerDevice, Place, StateLook, StyleTarget } from "../../types/design";
import {
  addNodes,
  heightOf,
  holdersOf,
  itemIds,
  outermost,
  partOf,
  placeOf,
  shellOf,
  siblingsAt,
  slotsOf,
  takenIds,
  withInside,
  writtenArea,
  writtenEntry,
  writtenPage,
  type DesignDocument,
  type PartNode,
} from "./document";

/** Why a command cannot be done; `words.ts` says each in words. */
export type Reason =
  /** There is no such part or place (any more). */
  | "missing"
  | "inside_itself"
  | "holds_nothing"
  | "too_deep"
  | "too_many"
  | "id_taken"
  /** Content of another kind or id than the part has. */
  | "other_part"
  /** A column or item that still holds parts cannot be left out of new content. */
  | "holds_parts"
  /** A translation showing the original's design has no looks of its own. */
  | "follows"
  /** Without `design.use` only content may change. */
  | "content_only";

export class Refused extends Error {
  readonly reason: Reason;

  constructor(reason: Reason) {
    super(reason);
    this.name = "Refused";
    this.reason = reason;
  }
}

export const MOST_PARTS = TABLE.limits.parts ?? 1000;
export const MOST_LEVELS = TABLE.limits.depth ?? 8;

/** The document while a command changes it. */
interface Draft {
  nodes: Map<string, PartNode>;
  top: readonly string[];
  entries: Map<string, PartDesign>;
  page: PageDesign | undefined;
  off: boolean;
  readonly follows: boolean;
}

/**
 * Why `count` parts, `height` levels deep, may not be put at `place`; `null` when they may.
 * `moving` are the parts being moved, which cannot go inside themselves.
 */
export function placeProblem(doc: Pick<DesignDocument, "nodes" | "top">, place: Pick<Place, "parent" | "slot">, height: number, count: number, moving: readonly string[] = []): Reason | null {
  if (place.parent !== null) {
    const holder = doc.nodes.get(place.parent);
    if (holder === undefined) {
      return "missing";
    }
    const holders = [place.parent, ...holdersOf(doc, place.parent)];
    if (moving.some((id) => holders.includes(id))) {
      return "inside_itself";
    }
    if (holder.slots.length === 0) {
      return "holds_nothing";
    }
    if (holders.length + height > MOST_LEVELS) {
      return "too_deep";
    }
  } else if (height > MOST_LEVELS) {
    return "too_deep";
  }
  if (siblingsAt(doc, place.parent, place.slot) === undefined) {
    return "missing";
  }
  return doc.nodes.size + count > MOST_PARTS ? "too_many" : null;
}

function setSiblings(draft: Draft, parent: string | null, slot: number, ids: readonly string[]): void {
  if (parent === null) {
    draft.top = ids;
    return;
  }
  const holder = draft.nodes.get(parent);
  if (holder !== undefined) {
    draft.nodes.set(parent, { ...holder, slots: holder.slots.map((now, index) => (index === slot ? ids : now)) });
  }
}

function takeOut(draft: Draft, id: string): void {
  const node = draft.nodes.get(id);
  if (node !== undefined) {
    setSiblings(draft, node.parent, node.slot, (siblingsAt(draft, node.parent, node.slot) ?? []).filter((other) => other !== id));
  }
}

function putIn(draft: Draft, ids: readonly string[], place: Place): void {
  const now = siblingsAt(draft, place.parent, place.slot);
  if (now === undefined || place.index < 0 || place.index > now.length) {
    throw new Refused("missing");
  }
  setSiblings(draft, place.parent, place.slot, [...now.slice(0, place.index), ...ids, ...now.slice(place.index)]);
  for (const id of ids) {
    const node = draft.nodes.get(id);
    if (node !== undefined && (node.parent !== place.parent || node.slot !== place.slot)) {
      draft.nodes.set(id, { ...node, parent: place.parent, slot: place.slot });
    }
  }
}

function setEntry(draft: Draft, id: string, entry: PartDesign | undefined): void {
  const written = writtenEntry(entry);
  if (written === undefined) {
    draft.entries.delete(id);
  } else {
    draft.entries.set(id, written);
  }
}

const several = (name: string, commands: Command[]): Command => (commands.length === 1 && commands[0] !== undefined ? commands[0] : { do: "together", name, commands });

function insert(draft: Draft, { place, parts, design }: Extract<Command, { do: "insert" }>, limits: boolean): Command {
  const added = new Map<string, PartNode>();
  const ids = addNodes(added, parts, place.parent, place.slot);
  const taken = takenIds(draft);
  let count = 0;
  const visit = (part: DesignedPart) => {
    count += 1;
    for (const id of [part.id, ...itemIds(part)]) {
      if (taken.has(id)) {
        throw new Refused("id_taken");
      }
      taken.add(id);
    }
    slotsOf(part).flat().forEach(visit);
  };
  parts.forEach(visit);
  const height = Math.max(0, ...ids.map((id) => heightOf({ nodes: added }, id)));
  const problem = placeProblem(draft, place, height, count);
  if (problem !== null && (limits || (problem !== "too_deep" && problem !== "too_many"))) {
    throw new Refused(problem);
  }
  for (const [id, node] of added) {
    draft.nodes.set(id, node);
    if (!draft.follows && Object.hasOwn(design, id)) {
      setEntry(draft, id, design[id]);
    }
  }
  putIn(draft, ids, place);
  return { do: "remove", ids };
}

function remove(draft: Draft, ids: readonly string[]): Command {
  const gone = outermost(draft, ids);
  if (gone.length === 0) {
    throw new Refused("missing");
  }
  // Put back in the order of the page, each at the index it had: all before it are there again.
  const back = gone.map((id): Command => {
    const design = Object.create(null) as Record<string, PartDesign>;
    if (!draft.follows) {
      for (const inside of withInside(draft, id)) {
        const entry = draft.entries.get(inside);
        if (entry !== undefined) {
          design[inside] = entry;
        }
      }
    }
    return { do: "insert", place: placeOf(draft, id) ?? { parent: null, slot: 0, index: 0 }, parts: [partOf(draft.nodes, id)], design };
  });
  for (const id of gone) {
    const inside = withInside(draft, id);
    takeOut(draft, id);
    for (const one of inside) {
      draft.nodes.delete(one);
      // The original's looks stay: they are not this page's, and undo needs them.
      if (!draft.follows) {
        draft.entries.delete(one);
      }
    }
  }
  return several("insert", back);
}

/** `to.index` counts the parts that stay: the list as it is once `ids` are taken out of it. */
function move(draft: Draft, { ids, to }: Extract<Command, { do: "move" }>, limits: boolean): Command {
  const moved = outermost(draft, ids);
  if (moved.length === 0) {
    throw new Refused("missing");
  }
  const height = Math.max(...moved.map((id) => heightOf(draft, id)));
  const problem = placeProblem(draft, to, height, 0, moved);
  if (problem !== null && (limits || (problem !== "too_deep" && problem !== "too_many"))) {
    throw new Refused(problem);
  }
  const before = moved.map((id) => {
    const place = placeOf(draft, id) ?? { parent: null, slot: 0, index: 0 };
    return { id, place, after: siblingsAt(draft, place.parent, place.slot)?.[place.index - 1] };
  });
  for (const id of moved) {
    takeOut(draft, id);
  }
  putIn(draft, moved, to);
  // Back one by one, in the order of the page, each to just after the part that was before it.
  const lists = new Map<string, readonly string[]>();
  const key = (place: Pick<Place, "parent" | "slot">) => `${place.slot} ${place.parent ?? ""}`;
  for (const place of [to, ...before.map((entry) => entry.place)]) {
    lists.set(key(place), siblingsAt(draft, place.parent, place.slot) ?? []);
  }
  const back = before.map(({ id, place, after }): Command => {
    lists.set(key(to), (lists.get(key(to)) ?? []).filter((other) => other !== id));
    const list = lists.get(key(place)) ?? [];
    const index = after === undefined ? 0 : list.indexOf(after) + 1;
    lists.set(key(place), [...list.slice(0, index), id, ...list.slice(index)]);
    return { do: "move", ids: [id], to: { ...place, index } };
  });
  return several("move", back);
}

/**
 * New content for a part. The parts inside are not in it (what `part` says of them is passed
 * over): each stays with its item, found by the item's id, or with its column, found by position.
 * An item or column that is left out must be empty.
 */
function setContent(draft: Draft, { id, part }: Extract<Command, { do: "set_content" }>): Command {
  const node = draft.nodes.get(id);
  if (node === undefined) {
    throw new Refused("missing");
  }
  if (part.id !== id || part.kind !== node.part.kind) {
    throw new Refused("other_part");
  }
  const had = itemIds(node.part);
  const has = itemIds(part);
  if (has.length > 0 && has.join(" ") !== had.join(" ")) {
    const taken = takenIds(draft);
    had.forEach((item) => taken.delete(item));
    for (const item of has) {
      if (taken.has(item)) {
        throw new Refused("id_taken");
      }
      taken.add(item);
    }
  }
  const shell = shellOf(part);
  const count = slotsOf(shell).length;
  const byItem = had.length > 0 || has.length > 0;
  const from = Array.from({ length: count }, (_, index) => (byItem ? had.indexOf(has[index] ?? "") : index));
  if (node.slots.some((ids, index) => ids.length > 0 && !from.includes(index))) {
    throw new Refused("holds_parts");
  }
  const slots = from.map((index) => node.slots[index] ?? []);
  draft.nodes.set(id, { ...node, part: shell, slots });
  slots.forEach((ids, slot) => {
    for (const inside of ids) {
      const child = draft.nodes.get(inside);
      if (child !== undefined && child.slot !== slot) {
        draft.nodes.set(inside, { ...child, slot });
      }
    }
  });
  return { do: "set_content", id, part: node.part };
}

/** `values` put on `now` (`null` takes a value away), and what puts them back. */
function changed<T extends object>(now: T | undefined, values: object): [T, Record<string, unknown>] {
  const next = new Map<string, unknown>(Object.entries(now ?? {}));
  const back: Record<string, unknown> = {};
  for (const [name, value] of Object.entries(values) as [string, unknown][]) {
    back[name] = next.get(name) ?? null;
    if (value === null || value === undefined) {
      next.delete(name);
    } else {
      next.set(name, value);
    }
  }
  return [Object.fromEntries(next) as T, back];
}

/** The look `target` names in one area. */
export function lookAt(styles: AreaStyles | undefined, { state, device }: Pick<StyleTarget, "state" | "device">): Look | undefined {
  const plain = state === undefined ? styles : styles?.[state];
  if (device !== undefined) {
    const at: PerDevice = plain?.at ?? {};
    return Object.hasOwn(at, device) ? at[device] : undefined;
  }
  if (state === undefined) {
    return styles?.base;
  }
  const look: StateLook = { ...styles?.[state] };
  delete look.at;
  return look;
}

function withLook(styles: AreaStyles | undefined, { state, device }: Pick<StyleTarget, "state" | "device">, look: Look): AreaStyles {
  if (state === undefined) {
    return device === undefined ? { ...styles, base: look } : { ...styles, at: { ...styles?.at, [device]: look } };
  }
  const now: StateLook = styles?.[state] ?? {};
  return { ...styles, [state]: device === undefined ? { ...look, ...(now.at === undefined ? {} : { at: now.at }) } : { ...now, at: { ...now.at, [device]: look } } };
}

/** The styles of one area of a part, or of the page. */
export function stylesOf(doc: Pick<DesignDocument, "entries" | "page">, part: string | null, area: string): AreaStyles | undefined {
  if (part === null) {
    return doc.page?.styles;
  }
  const styles = doc.entries.get(part)?.styles;
  return styles !== undefined && Object.hasOwn(styles, area) ? styles[area] : undefined;
}

function setStyle(draft: Draft, { target, values }: Extract<Command, { do: "set_style" }>): Command {
  const { part, area } = target;
  if (part !== null && !draft.nodes.has(part)) {
    throw new Refused("missing");
  }
  const styles = stylesOf(draft, part, area);
  const [look, back] = changed<Look>(lookAt(styles, target), values);
  const next = writtenArea(withLook(styles, target, look));
  if (part === null) {
    draft.page = writtenPage({ ...draft.page, styles: next });
  } else {
    const entry = draft.entries.get(part);
    setEntry(draft, part, { ...entry, styles: { ...entry?.styles, [area]: next ?? {} } });
  }
  return { do: "set_style", target, values: back };
}

function run(draft: Draft, command: Command, limits: boolean): Command {
  if (draft.follows && (command.do === "set_style" || command.do === "set_part" || command.do === "set_page" || command.do === "set_off")) {
    throw new Refused("follows");
  }
  switch (command.do) {
    case "insert":
      return insert(draft, command, limits);
    case "remove":
      return remove(draft, command.ids);
    case "move":
      return move(draft, command, limits);
    case "set_content":
      return setContent(draft, command);
    case "set_style":
      return setStyle(draft, command);
    case "set_part": {
      if (!draft.nodes.has(command.id)) {
        throw new Refused("missing");
      }
      const [entry, values] = changed<PartDesign>(draft.entries.get(command.id), command.values);
      setEntry(draft, command.id, entry);
      return { do: "set_part", id: command.id, values };
    }
    case "set_page": {
      const [page, values] = changed<PageDesign>(draft.page, command.values);
      draft.page = writtenPage(page);
      return { do: "set_page", values };
    }
    case "set_off": {
      const before = draft.off;
      draft.off = command.off;
      return { do: "set_off", off: before };
    }
    case "together":
      return { do: "together", name: command.name, commands: command.commands.map((one) => run(draft, one, limits)).reverse() };
  }
}

/** `doc` after `command`, and the command that undoes it. Throws {@link Refused}, with nothing changed. */
export function apply(doc: DesignDocument, command: Command, { limits = true }: { limits?: boolean } = {}): { doc: DesignDocument; reverse: Command } {
  const draft: Draft = { ...doc, nodes: new Map(doc.nodes), entries: new Map(doc.entries) };
  const reverse = run(draft, command, limits);
  return { doc: draft, reverse };
}

/** Whether `command` changes nothing but content: all a person without `design.use` may do. */
export function isContentOnly(command: Command): boolean {
  return command.do === "set_content" || (command.do === "together" && command.commands.every(isContentOnly));
}
