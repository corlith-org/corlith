/**
 * A page being designed, held for editing: a map from id to part with its parent and its ordered
 * children (docs/design/page-designer.md, section 6.2). Documents are never changed in place; a
 * change shares everything it does not touch, so a component that shows one part can tell by
 * identity whether it must draw again.
 *
 * Ids may be `__proto__` or `constructor`: what is kept by id is in a `Map`, and what is written
 * by id is in an object without a prototype.
 */
import { TABLE } from "../compile/compile";
import type { AreaStyles, Design, DesignedComposition, DesignedKind, DesignedPart, Look, OwnDesign, PageDesign, PartDesign, PerDevice, Place, StateLook } from "../../types/design";

export interface PartNode {
  readonly id: string;
  /** The part without the parts inside it: its lists of parts are empty. */
  readonly part: DesignedPart;
  /** `null`: directly on the page. */
  readonly parent: string | null;
  /** Which column or item of the parent it is in (0 where the parent has only `parts`). */
  readonly slot: number;
  /** The ids inside, one list for each column or item; none for a part that holds no parts. */
  readonly slots: readonly (readonly string[])[];
}

export interface DesignDocument {
  readonly nodes: ReadonlyMap<string, PartNode>;
  /** The parts directly on the page. */
  readonly top: readonly string[];
  /** `design.parts`. */
  readonly entries: ReadonlyMap<string, PartDesign>;
  readonly page: PageDesign | undefined;
  readonly off: boolean;
  /** A translation showing the original's design: `entries` and `page` are the original's and stay as they are. */
  readonly follows: boolean;
}

// ---------------------------------------------------------------------------------------
// The lists of parts inside a part
// ---------------------------------------------------------------------------------------

/** The lists of parts directly inside `part`, in order: one for each column or item. */
export function slotsOf(part: DesignedPart): DesignedPart[][] {
  switch (part.kind) {
    case "columns":
      return part.columns.map((column) => column.parts);
    case "group":
    case "box":
    case "side_panel":
    case "hint":
      return [part.parts];
    case "piece":
      return part.parts === undefined ? [] : [part.parts];
    case "tabs":
    case "accordion":
    case "slides":
    case "flip":
      return part.items.map((item) => item.parts);
    default:
      return [];
  }
}

/** `part` with `lists` as the parts inside it, in the order of {@link slotsOf}. */
export function withSlots(part: DesignedPart, lists: readonly DesignedPart[][]): DesignedPart {
  const at = (index: number) => lists[index] ?? [];
  switch (part.kind) {
    case "columns":
      return { ...part, columns: part.columns.map((column, index) => ({ ...column, parts: at(index) })) };
    case "group":
    case "box":
    case "side_panel":
    case "hint":
      return { ...part, parts: at(0) };
    case "piece":
      return part.parts === undefined ? part : { ...part, parts: at(0) };
    case "tabs":
    case "accordion":
    case "slides":
    case "flip":
      return { ...part, items: part.items.map((item, index) => ({ ...item, parts: at(index) })) } as DesignedPart;
    default:
      return part;
  }
}

/** `part` without the parts inside it. */
export function shellOf(part: DesignedPart): DesignedPart {
  return withSlots(part, []);
}

/** The ids of a part's own items (tabs, panels, slides, sides, pictures). */
export function itemIds(part: DesignedPart): string[] {
  return "items" in part && part.kind !== "list" ? part.items.map((item) => item.id) : [];
}

// ---------------------------------------------------------------------------------------
// One written form for a design, so that a change and its reverse give the same bytes
// ---------------------------------------------------------------------------------------

/** `object` with `order` first, in that order, then what it does not name; `undefined` left out. */
function inOrder<T extends object>(object: T, order: readonly string[]): T {
  const source = object as Record<string, unknown>;
  const names = [...order.filter((name) => Object.hasOwn(source, name)), ...Object.keys(source).filter((name) => !order.includes(name))];
  return Object.fromEntries(names.filter((name) => source[name] !== undefined).map((name) => [name, source[name]])) as T;
}

const PROPERTY_ORDER = TABLE.properties.map((property) => property.name);
const AREA_ORDER = ["base", "at", "hover", "focus", "active", "selected"];
const ENTRY_ORDER = ["name", "anchor", "element", "label", "hide_on", "motion", "scroll", "tilts", "conditions", "loads", "pattern", "edges", "shared", "styles"];
const PAGE_ORDER = ["frame", "hide_title", "reading_bar", "to_top", "snaps", "dots", "styles"];

const isEmpty = (value: object | undefined) => value === undefined || Object.keys(value).length === 0;

function orderedDevices(at: PerDevice | undefined): PerDevice | undefined {
  const looks = Object.entries(at ?? {})
    .filter(([, look]) => !isEmpty(look))
    .sort(([a], [b]) => (a < b ? -1 : 1))
    .map(([name, look]): [string, Look] => [name, inOrder(look ?? {}, PROPERTY_ORDER)]);
  return looks.length === 0 ? undefined : (Object.fromEntries(looks));
}

/** `styles` in its written form, without what is empty; `undefined` when nothing is left. */
export function writtenArea(styles: AreaStyles | undefined): AreaStyles | undefined {
  const out: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(styles ?? {}) as [string, Look | StateLook | PerDevice][]) {
    if (key === "at") {
      out.at = orderedDevices(value as PerDevice);
    } else if (key === "base") {
      out.base = isEmpty(value) ? undefined : inOrder(value as Look, PROPERTY_ORDER);
    } else {
      const { at, ...look } = value as StateLook;
      const devices = orderedDevices(at);
      const state = { ...inOrder(look, PROPERTY_ORDER), ...(devices === undefined ? {} : { at: devices }) };
      out[key] = isEmpty(state) ? undefined : state;
    }
  }
  const written = inOrder(out, AREA_ORDER);
  return isEmpty(written) ? undefined : (written);
}

/** An entry of `design.parts` in its written form; `undefined` when it says nothing. */
export function writtenEntry(entry: PartDesign | undefined): PartDesign | undefined {
  if (entry === undefined) {
    return undefined;
  }
  const areas = Object.entries(entry.styles ?? {})
    .map(([area, styles]): [string, AreaStyles | undefined] => [area, writtenArea(styles)])
    .filter(([, styles]) => styles !== undefined)
    .sort(([a], [b]) => (a < b ? -1 : 1));
  const written = inOrder({ ...entry, styles: areas.length === 0 ? undefined : (Object.fromEntries(areas) as PartDesign["styles"]) }, ENTRY_ORDER);
  return isEmpty(written) ? undefined : written;
}

export function writtenPage(page: PageDesign | undefined): PageDesign | undefined {
  if (page === undefined) {
    return undefined;
  }
  const written = inOrder({ ...page, styles: writtenArea(page.styles) }, PAGE_ORDER);
  return isEmpty(written) ? undefined : written;
}

// ---------------------------------------------------------------------------------------
// In and out
// ---------------------------------------------------------------------------------------

/** Put `parts` and all they hold into `nodes`; the ids of `parts` in order. */
export function addNodes(nodes: Map<string, PartNode>, parts: readonly DesignedPart[], parent: string | null, slot: number): string[] {
  return parts.map((part) => {
    const slots = slotsOf(part).map((inside, index) => addNodes(nodes, inside, part.id, index));
    nodes.set(part.id, { id: part.id, part: shellOf(part), parent, slot, slots });
    return part.id;
  });
}

/** Part `id` with everything in it, as stored. */
export function partOf(nodes: ReadonlyMap<string, PartNode>, id: string): DesignedPart {
  const node = nodes.get(id);
  if (node === undefined) {
    throw new Error(`no part ${id}`);
  }
  return node.slots.length === 0 ? node.part : withSlots(node.part, node.slots.map((ids) => ids.map((inside) => partOf(nodes, inside))));
}

/** Open a stored page. `followed` is the original's design, for a translation that shows it. */
export function openDocument(value: DesignedComposition, followed: OwnDesign | null = null): DesignDocument {
  const nodes = new Map<string, PartNode>();
  const top = addNodes(nodes, value.parts, null, 0);
  const follows = value.design !== undefined && "follow" in value.design;
  const own: OwnDesign = value.design === undefined ? { version: 1 } : "follow" in value.design ? (followed ?? { version: 1 }) : value.design;
  const entries = new Map<string, PartDesign>();
  for (const [id, entry] of Object.entries(own.parts ?? {})) {
    const written = writtenEntry(entry);
    // An entry without a part is refused by the server; the original's may name parts only it has.
    if (written !== undefined && nodes.has(id)) {
      entries.set(id, written);
    }
  }
  return { nodes, top, entries, page: writtenPage(own.page), off: own.off === true, follows };
}

/** The page as it is stored. */
export function storedForm(doc: DesignDocument): DesignedComposition {
  const parts = doc.top.map((id) => partOf(doc.nodes, id));
  if (doc.follows) {
    return { parts, design: { version: 1, follow: true } };
  }
  const entries = Object.create(null) as Record<string, PartDesign>;
  for (const id of inOrderOfPage(doc)) {
    const entry = doc.entries.get(id);
    if (entry !== undefined) {
      entries[id] = entry;
    }
  }
  const design: Design = {
    version: 1,
    ...(doc.off ? { off: true as const } : {}),
    ...(doc.page === undefined ? {} : { page: doc.page }),
    ...(isEmpty(entries) ? {} : { parts: entries }),
  };
  return { parts, design };
}

// ---------------------------------------------------------------------------------------
// Looking things up
// ---------------------------------------------------------------------------------------

/** The ids in one list of parts; `undefined` when there is no such list. */
export function siblingsAt(doc: Pick<DesignDocument, "nodes" | "top">, parent: string | null, slot: number): readonly string[] | undefined {
  return parent === null ? (slot === 0 ? doc.top : undefined) : doc.nodes.get(parent)?.slots[slot];
}

/** Where part `id` is. */
export function placeOf(doc: DesignDocument, id: string): Place | null {
  const node = doc.nodes.get(id);
  if (node === undefined) {
    return null;
  }
  return { parent: node.parent, slot: node.slot, index: siblingsAt(doc, node.parent, node.slot)?.indexOf(id) ?? 0 };
}

/** `id` and every part inside it, in the order of the page. */
export function withInside(doc: Pick<DesignDocument, "nodes">, id: string): string[] {
  const node = doc.nodes.get(id);
  return node === undefined ? [] : [id, ...node.slots.flatMap((ids) => ids.flatMap((inside) => withInside(doc, inside)))];
}

/** Every part, depth first: the order in which the page is read. */
export function inOrderOfPage(doc: Pick<DesignDocument, "nodes" | "top">): string[] {
  return doc.top.flatMap((id) => withInside(doc, id));
}

/** The parts that hold `id`, the nearest first. */
export function holdersOf(doc: Pick<DesignDocument, "nodes">, id: string): string[] {
  const out: string[] = [];
  let parent = doc.nodes.get(id)?.parent ?? null;
  while (parent !== null) {
    out.push(parent);
    parent = doc.nodes.get(parent)?.parent ?? null;
  }
  return out;
}

/** Those of `ids` that exist and are not inside another of them, in the order of the page. */
export function outermost(doc: Pick<DesignDocument, "nodes" | "top">, ids: readonly string[]): string[] {
  const wanted = new Set(ids.filter((id) => doc.nodes.has(id)));
  if (wanted.size <= 1) {
    return [...wanted];
  }
  const free = new Set([...wanted].filter((id) => !holdersOf(doc, id).some((holder) => wanted.has(holder))));
  return inOrderOfPage(doc).filter((id) => free.has(id));
}

/** Levels of parts from `id` down, itself included. */
export function heightOf(doc: Pick<DesignDocument, "nodes">, id: string): number {
  const inside = doc.nodes.get(id)?.slots.flat() ?? [];
  return 1 + inside.reduce((most, child) => Math.max(most, heightOf(doc, child)), 0);
}

/** Every id in use: those of parts and those of items are one namespace. */
export function takenIds(doc: Pick<DesignDocument, "nodes">): Set<string> {
  const out = new Set<string>();
  for (const node of doc.nodes.values()) {
    out.add(node.id);
    for (const id of itemIds(node.part)) {
      out.add(id);
    }
  }
  return out;
}

/** Whether a part of this kind holds parts (a piece: when its package says so, which shows in the part). */
export function holdsParts(node: PartNode | undefined): boolean {
  return node !== undefined && node.slots.length > 0;
}

/** The areas of a kind that can have a look. */
export function areasOf(kind: DesignedKind | "page"): string[] {
  return Object.keys(TABLE.kinds[kind] ?? {});
}
