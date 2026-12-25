/** Where parts can go: the places of a page in reading order, and the steps keys and buttons take through them. */
import { omit } from "../../lib/composition";
import type { Command, DesignedPart, Place } from "../../types/design";
import { placeProblem, type Reason } from "./commands";
import { heightOf, itemIds, outermost, placeOf, siblingsAt, withInside, type DesignDocument } from "./document";

export interface OfferedPlace extends Place {
  /** Why the parts cannot go there; `null` when they can. */
  problem: Reason | null;
}

const samePlace = (a: Place, b: Place) => a.parent === b.parent && a.slot === b.slot && a.index === b.index;

/**
 * Every place of the page for `ids` in reading order, their own places included, with why one is
 * not allowed. Places inside the parts themselves are not listed. An index counts the parts that
 * stay, as in the `move` command.
 */
export function placesFor(doc: DesignDocument, ids: readonly string[]): OfferedPlace[] {
  const moving = outermost(doc, ids);
  const still = new Set(moving);
  const height = Math.max(1, ...moving.map((id) => heightOf(doc, id)));
  const out: OfferedPlace[] = [];
  const visit = (parent: string | null, slot: number, list: readonly string[]) => {
    const staying = list.filter((id) => !still.has(id));
    const problem = placeProblem(doc, { parent, slot }, height, 0);
    for (const [index, id] of staying.entries()) {
      out.push({ parent, slot, index, problem });
      doc.nodes.get(id)?.slots.forEach((inside, at) => {
        visit(id, at, inside);
      });
    }
    out.push({ parent, slot, index: staying.length, problem });
  };
  visit(null, 0, doc.top);
  return out;
}

export type Step = "next" | "previous" | "into" | "out" | "first" | "last";

/** The place one step from `from`, and why the places passed over were not allowed. */
export function stepPlace(places: readonly OfferedPlace[], from: Place, step: Step, doc: DesignDocument): { place: OfferedPlace | null; passed: Reason[] } {
  const at = places.findIndex((place) => samePlace(place, from));
  const passed: Reason[] = [];
  const search = (candidates: readonly OfferedPlace[]) => {
    for (const place of candidates) {
      if (place.problem === null) {
        return place;
      }
      if (!passed.includes(place.problem)) {
        passed.push(place.problem);
      }
    }
    return null;
  };
  const deeper = (place: Place) => place.parent !== null && place.parent !== from.parent && insideOf(doc, place.parent, from.parent);
  switch (step) {
    case "next":
      return { place: search(places.slice(at + 1)), passed };
    case "previous":
      return { place: search(places.slice(0, Math.max(at, 0)).reverse()), passed };
    case "first":
      return { place: search(places), passed };
    case "last":
      return { place: search([...places].reverse()), passed };
    case "into":
      return { place: search(places.slice(at + 1).filter(deeper)), passed };
    case "out": {
      if (from.parent === null) {
        return { place: null, passed };
      }
      // Just after the part it was in.
      const holder = placeOf(doc, from.parent);
      return { place: holder === null ? null : (places.slice(at + 1).find((place) => place.parent === holder.parent && place.slot === holder.slot && place.problem === null) ?? null), passed };
    }
  }
}

function insideOf(doc: DesignDocument, id: string, holder: string | null): boolean {
  let now: string | null = id;
  while (now !== null) {
    now = doc.nodes.get(now)?.parent ?? null;
    if (now === holder) {
      return true;
    }
  }
  return false;
}

/** The place `ids` are at now, as a `move` would name it. */
export function presentPlace(doc: DesignDocument, ids: readonly string[]): Place | null {
  const moving = outermost(doc, ids);
  const place = moving[0] === undefined ? null : placeOf(doc, moving[0]);
  if (place === null) {
    return null;
  }
  const before = (siblingsAt(doc, place.parent, place.slot) ?? []).slice(0, place.index);
  return { ...place, index: before.filter((id) => !moving.includes(id)).length };
}

/** Just after part `id`, or at the end of the page. */
export function placeAfter(doc: DesignDocument, id: string | undefined): Place {
  const place = id === undefined ? null : placeOf(doc, id);
  return place === null ? { parent: null, slot: 0, index: doc.top.length } : { ...place, index: place.index + 1 };
}

/**
 * Where a new part goes: into the selected part when it holds parts and has none yet (into the
 * first of its columns or panels), else after it.
 */
export function placeForNew(doc: DesignDocument, id: string | undefined): Place {
  const slots = id === undefined ? undefined : doc.nodes.get(id)?.slots;
  return id !== undefined && slots !== undefined && slots.length > 0 && slots.every((inside) => inside.length === 0) ? { parent: id, slot: 0, index: 0 } : placeAfter(doc, id);
}

/** One place up or down among its neighbours, out of its box, or into the box before it: what Alt with the arrows does. */
export type Nudge = "up" | "down" | "out" | "into";

/** The move for `nudge`, or why there is none. */
export function nudge(doc: DesignDocument, ids: readonly string[], way: Nudge): Command | Reason | null {
  const moving = outermost(doc, ids);
  const from = presentPlace(doc, moving);
  const first = moving[0];
  if (from === null || first === undefined) {
    return null;
  }
  const staying = (siblingsAt(doc, from.parent, from.slot) ?? []).filter((id) => !moving.includes(id));
  let to: Place | null = null;
  if (way === "up" || way === "down") {
    const index = from.index + (way === "up" ? -1 : 1);
    to = index < 0 || index > staying.length ? null : { ...from, index };
  } else if (way === "out") {
    const holder = from.parent === null ? null : placeOf(doc, from.parent);
    to = holder === null ? null : { ...holder, index: holder.index + 1 };
  } else {
    // The nearest box before it, else the one after it.
    const box = [...staying.slice(0, from.index).reverse(), ...staying.slice(from.index)].find((id) => (doc.nodes.get(id)?.slots.length ?? 0) > 0);
    const holder = box === undefined ? undefined : doc.nodes.get(box);
    if (holder !== undefined) {
      const slot = holder.slots.length - 1;
      to = { parent: holder.id, slot, index: holder.slots[slot]?.length ?? 0 };
    }
  }
  if (to === null) {
    return null;
  }
  const height = Math.max(...moving.map((id) => heightOf(doc, id)));
  return placeProblem(doc, to, height, 0, moving) ?? { do: "move", ids: moving, to };
}

/** Column or item `from` of part `id` put at `to` among the others, with the parts in it. */
export function moveItem(doc: DesignDocument, id: string, from: number, to: number): Command | null {
  const node = doc.nodes.get(id);
  if (node === undefined) {
    return null;
  }
  const part = node.part;
  const reorder = <T,>(list: readonly T[]): T[] => {
    const next = [...list];
    next.splice(to, 0, ...next.splice(from, 1));
    return next;
  };
  if (itemIds(part).length > 0 && "items" in part) {
    const count = part.items.length;
    if (from === to || from < 0 || to < 0 || from >= count || to >= count) {
      return null;
    }
    return { do: "set_content", id, part: { ...part, items: reorder<unknown>(part.items) } as DesignedPart };
  }
  if (part.kind === "columns" && from !== to && from >= 0 && to >= 0 && from < node.slots.length && to < node.slots.length) {
    // Columns have no ids: their parts change places instead.
    const wanted = reorder(node.slots);
    const commands: Command[] = wanted.flatMap((ids, slot) => (ids.length === 0 || ids === node.slots[slot] ? [] : [{ do: "move" as const, ids: [...ids], to: { parent: id, slot, index: 0 } }]));
    return commands.length === 0 ? null : { do: "together", name: "move", commands };
  }
  return null;
}

/** Part `id` without its column `index`; `null` while parts are in it. */
export function withoutColumn(doc: DesignDocument, id: string, index: number): Command | null {
  const node = doc.nodes.get(id);
  if (node?.part.kind !== "columns" || node.slots[index]?.length !== 0) {
    return null;
  }
  // Columns are told apart by their place alone: the empty one goes to the end first.
  const last = node.slots.length - 1;
  const move = index === last ? null : moveItem(doc, id, index, last);
  const fewer: Command = { do: "set_content", id, part: { ...node.part, columns: node.part.columns.slice(0, last) } };
  return { do: "together", name: "set_content", commands: move === null ? [fewer] : [move, fewer] };
}

/** `ids` in a new box, where the first of them is now. */
export function wrapped(doc: DesignDocument, ids: readonly string[], box: string): Command | null {
  const inside = outermost(doc, ids);
  const place = inside[0] === undefined ? null : placeOf(doc, inside[0]);
  if (place === null) {
    return null;
  }
  return {
    do: "together",
    name: "wrap",
    commands: [
      { do: "insert", place, parts: [{ kind: "box", id: box, parts: [] }], design: {} },
      { do: "move", ids: inside, to: { parent: box, slot: 0, index: 0 } },
    ],
  };
}

/** The parts `ids` again, just after the last of them, with new ids. */
export function copyOf(doc: DesignDocument, ids: readonly string[], newId: () => string, partAt: (id: string) => DesignedPart): Extract<Command, { do: "insert" }> | null {
  const chosen = outermost(doc, ids);
  const last = chosen.at(-1);
  if (last === undefined) {
    return null;
  }
  const names = new Map<string, string>();
  const design = Object.create(null) as Extract<Command, { do: "insert" }>["design"];
  for (const id of chosen.flatMap((top) => withInside(doc, top))) {
    const name = newId();
    names.set(id, name);
    const entry = doc.entries.get(id);
    if (entry !== undefined && !doc.follows) {
      // An anchor names one place of a page.
      design[name] = omit(entry, "anchor");
    }
  }
  const rename = (value: unknown): unknown => {
    if (Array.isArray(value)) {
      return value.map(rename);
    }
    if (typeof value !== "object" || value === null) {
      return value;
    }
    const part = value as DesignedPart;
    const copy = { ...part, id: names.get(part.id) ?? newId() } as Record<string, unknown>;
    if (Array.isArray(copy.parts)) {
      copy.parts = rename(copy.parts);
    }
    if (part.kind === "columns") {
      copy.columns = part.columns.map((column) => ({ ...column, parts: rename(column.parts) }));
    } else if (itemIds(part).length > 0 && "items" in part) {
      copy.items = (part.items as object[]).map((item) => ({ ...item, id: newId(), ...("parts" in item ? { parts: rename(item.parts) } : {}) }));
    }
    return copy;
  };
  return { do: "insert", place: placeAfter(doc, last), parts: chosen.map((id) => rename(partAt(id)) as DesignedPart), design };
}
