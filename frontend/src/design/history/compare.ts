/** What differs between two versions of a page, part by part: parts are the same when their ids are. */
import type { PartDesign } from "../../types/design";
import { itemIds, inOrderOfPage, siblingsAt, withInside, type DesignDocument, type PartNode } from "../store/document";

export interface Change {
  id: string;
  /** In which of the two versions the part is to be found: a removed one only in the older. */
  in: "older" | "newer";
  added: boolean;
  removed: boolean;
  moved: boolean;
  /** What it says: words, pictures, links. */
  content: boolean;
  /** How it looks. */
  look: boolean;
  /** Its name, anchor, conditions, movements, where it is hidden. */
  settings: boolean;
  /** Parts inside an added or removed one, which are not listed themselves. */
  inside: number;
}

export interface Comparison {
  changes: Change[];
  /** The look or the settings of the page itself differ. */
  page: boolean;
}

/** Whether two stored values say the same, whatever the order of their keys. */
export function same(a: unknown, b: unknown): boolean {
  if (a === b) {
    return true;
  }
  if (typeof a !== "object" || typeof b !== "object" || a === null || b === null || Array.isArray(a) !== Array.isArray(b)) {
    return false;
  }
  const [left, right] = [a as Record<string, unknown>, b as Record<string, unknown>];
  const keys = Object.keys(left).filter((key) => left[key] !== undefined);
  return keys.length === Object.keys(right).filter((key) => right[key] !== undefined).length && keys.every((key) => Object.hasOwn(right, key) && same(left[key], right[key]));
}

/** The list a part is in, by what stays the same when tabs or slides change places. */
function listOf(doc: DesignDocument, node: PartNode): string {
  const holder = node.parent === null ? undefined : doc.nodes.get(node.parent);
  return JSON.stringify([node.parent, holder === undefined ? 0 : (itemIds(holder.part)[node.slot] ?? node.slot)]);
}

/** Those of `now` that are not in the longest run that kept its order since `before`: the fewest that can have moved. */
function movedAmong(before: readonly string[], now: readonly string[]): string[] {
  const was = new Map(before.map((id, index) => [id, index]));
  const stayed = now.filter((id) => was.has(id));
  /** `ends[n]`: the part that ends the best run of n + 1; `from`: the one before each in its run. */
  const ends: string[] = [];
  const from = new Map<string, string | undefined>();
  const place = (id: string | undefined) => (id === undefined ? -1 : (was.get(id) ?? -1));
  for (const id of stayed) {
    let low = 0;
    let high = ends.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (place(ends[middle]) < place(id)) {
        low = middle + 1;
      } else {
        high = middle;
      }
    }
    from.set(id, ends[low - 1]);
    ends[low] = id;
  }
  const kept = new Set<string>();
  for (let id = ends.at(-1); id !== undefined; id = from.get(id)) {
    kept.add(id);
  }
  return stayed.filter((id) => !kept.has(id));
}

const looksOf = (entry: PartDesign | undefined) => [entry?.styles, entry?.shared];
const settingsOf = (entry: PartDesign | undefined) => [entry?.name, entry?.anchor, entry?.element, entry?.label, entry?.hide_on, entry?.motion, entry?.scroll, entry?.conditions];

export function compareVersions(older: DesignDocument, newer: DesignDocument): Comparison {
  const moved = new Set<string>();
  for (const id of newer.nodes.keys()) {
    const [was, is] = [older.nodes.get(id), newer.nodes.get(id)];
    if (was !== undefined && is !== undefined && listOf(older, was) !== listOf(newer, is)) {
      moved.add(id);
    }
  }
  const lists = new Set([null, ...newer.nodes.keys()].flatMap((parent) => (parent === null ? [newer.top] : (newer.nodes.get(parent)?.slots ?? []))));
  for (const list of lists) {
    const stayed = list.filter((id) => older.nodes.has(id) && !moved.has(id));
    const [first] = stayed;
    const was = first === undefined ? undefined : older.nodes.get(first);
    if (was !== undefined) {
      movedAmong(siblingsAt(older, was.parent, was.slot) ?? [], stayed).forEach((id) => moved.add(id));
    }
  }
  const base = { added: false, removed: false, moved: false, content: false, look: false, settings: false, inside: 0 };
  const changes = inOrderOfPage(newer).flatMap((id): Change[] => {
    const [was, is] = [older.nodes.get(id), newer.nodes.get(id)];
    if (is === undefined) {
      return [];
    }
    if (was === undefined) {
      const inside = withInside(newer, id).slice(1).filter((one) => !older.nodes.has(one)).length;
      return is.parent !== null && !older.nodes.has(is.parent) ? [] : [{ ...base, id, in: "newer", added: true, inside }];
    }
    const [before, after] = [older.entries.get(id), newer.entries.get(id)];
    const change: Change = { ...base, id, in: "newer", moved: moved.has(id), content: !same(was.part, is.part), look: !same(looksOf(before), looksOf(after)), settings: !same(settingsOf(before), settingsOf(after)) };
    return change.moved || change.content || change.look || change.settings ? [change] : [];
  });
  const removed = inOrderOfPage(older).flatMap((id): Change[] => {
    const node = older.nodes.get(id);
    if (node === undefined || newer.nodes.has(id) || (node.parent !== null && !newer.nodes.has(node.parent))) {
      return [];
    }
    return [{ ...base, id, in: "older", removed: true, inside: withInside(older, id).slice(1).filter((one) => !newer.nodes.has(one)).length }];
  });
  return { changes: [...changes, ...removed], page: !same(older.page, newer.page) || older.off !== newer.off };
}
