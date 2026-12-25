/**
 * Where things are on the canvas, in the frame's own document coordinates (scrolling changes
 * nothing). Places are measured once when a drag begins; finding the place under the pointer is
 * then arithmetic, whatever the size of the page.
 */
import type { Place } from "../../types/design";
import { placeProblem } from "../store/commands";
import { heightOf, siblingsAt, type DesignDocument } from "../store/document";

export interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export interface Point {
  x: number;
  y: number;
}

const contains = (box: Box, { x, y }: Point) => x >= box.left && x < box.right && y >= box.top && y < box.bottom;
export const overlaps = (a: Box, b: Box) => a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
export const encloses = (outer: Box, inner: Box) => inner.left >= outer.left && inner.right <= outer.right && inner.top >= outer.top && inner.bottom <= outer.bottom;

/** The element of part `id`. */
export function elementOf(root: ParentNode, id: string): HTMLElement | null {
  // Ids are letters, digits, `_` and `-`: nothing to escape.
  return root.querySelector<HTMLElement>(`[data-part="${id}"]`);
}

/** Where `element` is in its document. One without a box of its own (`display: contents`) is as large as what is in it. */
export function boxOf(element: Element): Box {
  const view = element.ownerDocument.defaultView;
  const [x, y] = [view?.scrollX ?? 0, view?.scrollY ?? 0];
  let rect: Omit<Box, "x"> = element.getBoundingClientRect();
  if (rect.right - rect.left === 0 && rect.bottom - rect.top === 0 && element.firstElementChild !== null) {
    const range = element.ownerDocument.createRange();
    range.selectNodeContents(element);
    rect = range.getBoundingClientRect();
  }
  return { left: rect.left + x, top: rect.top + y, right: rect.right + x, bottom: rect.bottom + y };
}

/** One list of parts that could take what is dragged. */
interface MeasuredSlot {
  parent: string | null;
  slot: number;
  box: Box;
  /** The parts that stay, in order. */
  parts: Box[];
  /** Beside one another, not below. */
  across: boolean;
}

export interface DropPlace {
  place: Place;
  /** Where to draw the line that shows it. */
  line: Box;
}

export class Places {
  private readonly slots: MeasuredSlot[] = [];
  private readonly rightToLeft: boolean;

  /** Measure every place that could take `height` levels of parts; `moving` are the parts dragged, if they are on the page. */
  constructor(root: HTMLElement, doc: DesignDocument, moving: readonly string[], height: number, count: number) {
    this.rightToLeft = root.ownerDocument.defaultView?.getComputedStyle(root).direction === "rtl";
    const elements = new Map<string, HTMLElement>();
    for (const element of root.querySelectorAll<HTMLElement>("[data-part]")) {
      elements.set(element.dataset.part ?? "", element);
    }
    const empty = new Map<string, HTMLElement>();
    for (const element of root.querySelectorAll<HTMLElement>("[data-empty]")) {
      empty.set(element.dataset.empty ?? "", element);
    }
    const still = new Set(moving);
    const visit = (parent: string | null, slot: number, ids: readonly string[]) => {
      if (placeProblem(doc, { parent, slot }, height, count, moving) === null) {
        const staying = ids.filter((id) => !still.has(id));
        const first = elements.get(ids[0] ?? "");
        const holder = parent === null ? root : (first?.parentElement ?? empty.get(`${parent} ${slot}`) ?? elements.get(parent));
        if (holder !== undefined) {
          const parts = staying.flatMap((id) => {
            const element = elements.get(id);
            return element === undefined ? [] : [boxOf(element)];
          });
          const pair = parts.findIndex((box, index) => index > 0 && parts[index - 1] !== undefined && box.top < (parts[index - 1]?.bottom ?? 0) - 1);
          this.slots.push({ parent, slot, box: boxOf(holder), parts, across: pair > 0 });
        }
      }
      for (const id of ids) {
        if (!still.has(id)) {
          doc.nodes.get(id)?.slots.forEach((inside, index) => {
            visit(id, index, inside);
          });
        }
      }
    };
    visit(null, 0, doc.top);
  }

  /** The place nearest `point`: in the innermost list it is over, or in the page. */
  at(point: Point): DropPlace | null {
    let found: MeasuredSlot | undefined = this.slots.find((slot) => slot.parent === null);
    for (const slot of this.slots) {
      // Near the edge of a box means beside it, not in it. A column may be one line high, with nothing
      // between its edge and its last part, so most of the line's lower half still means after that part.
      const edge = slot.parent === null ? 0 : Math.min(8, (slot.box.bottom - slot.box.top) / 6);
      if (contains({ ...slot.box, top: slot.box.top + edge, bottom: slot.box.bottom - edge }, point)) {
        found = slot;
      }
    }
    if (found === undefined) {
      return null;
    }
    const { parts, across, box } = found;
    const passed = (part: Box) => {
      if (!across) {
        return (part.top + part.bottom) / 2 < point.y;
      }
      const middle = (part.left + part.right) / 2;
      return part.bottom < point.y || (part.top <= point.y && (this.rightToLeft ? middle > point.x : middle < point.x));
    };
    let index = 0;
    parts.forEach((part, at) => {
      if (passed(part)) {
        index = at + 1;
      }
    });
    return { place: { parent: found.parent, slot: found.slot, index }, line: this.line(parts[index - 1], parts[index], box, across) };
  }

  /** Where to draw the line of `place`; `null` when it is not one of these. */
  lineOf(place: Place): Box | null {
    const slot = this.slots.find((one) => one.parent === place.parent && one.slot === place.slot);
    return slot === undefined ? null : this.line(slot.parts[place.index - 1], slot.parts[place.index], slot.box, slot.across);
  }

  private line(before: Box | undefined, after: Box | undefined, box: Box, across: boolean): Box {
    if (across) {
      const start = (part: Box) => (this.rightToLeft ? part.right : part.left);
      const end = (part: Box) => (this.rightToLeft ? part.left : part.right);
      const sameLine = before !== undefined && after !== undefined && after.top < before.bottom;
      const beside = before ?? after;
      const x = sameLine ? (end(before) + start(after)) / 2 : before !== undefined ? end(before) : after !== undefined ? start(after) : box.left;
      return { left: x, right: x, top: beside?.top ?? box.top, bottom: beside?.bottom ?? box.bottom };
    }
    const y = before !== undefined && after !== undefined ? (before.bottom + after.top) / 2 : before !== undefined ? before.bottom : after !== undefined ? after.top : (box.top + box.bottom) / 2;
    return { left: box.left, right: box.right, top: y, bottom: y };
  }
}

/** The places for parts that are on the page. */
export function placesForMove(root: HTMLElement, doc: DesignDocument, moving: readonly string[]): Places {
  return new Places(root, doc, moving, Math.max(1, ...moving.map((id) => heightOf(doc, id))), 0);
}

/** The parts a rectangle drawn on the page takes: those it touches, and a holder only when all of it is inside. */
export function partsIn(root: HTMLElement, doc: DesignDocument, box: Box): string[] {
  const out: string[] = [];
  const visit = (ids: readonly string[]) => {
    for (const id of ids) {
      const element = elementOf(root, id);
      const slots = doc.nodes.get(id)?.slots ?? [];
      const own = element === null ? null : boxOf(element);
      if (own === null || !overlaps(own, box)) {
        continue;
      }
      if (slots.length === 0 || encloses(box, own)) {
        out.push(id);
      } else {
        slots.forEach(visit);
      }
    }
  };
  visit(siblingsAt(doc, null, 0) ?? []);
  return out;
}
