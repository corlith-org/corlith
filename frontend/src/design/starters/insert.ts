/** A starter put on the page: one step of undo, with ids and anchors that are free there. */
import type { Translate } from "../../hooks/useMessages";
import type { Command, DesignedPart, OfferedPart, OwnDesign, Place } from "../../types/design";
import { without } from "../controls/types";
import { slotsOf, type DesignDocument } from "../store/document";
import { made, type Pictures, type Starter } from "./make";

/** The kinds of part in a starter. */
function kindsOf(starter: Starter, pictures: Pictures): Set<string> {
  const kinds = new Set<string>();
  const visit = (part: DesignedPart) => {
    kinds.add(part.kind);
    slotsOf(part).flat().forEach(visit);
  };
  made(starter, () => "", pictures, (id) => id).parts.forEach(visit);
  return kinds;
}

/** Those of `starters` made of parts the field offers alone. */
export function usable(starters: readonly Starter[], offered: readonly OfferedPart[], pictures: Pictures): Starter[] {
  const may = new Set<string>(offered.map(({ kind }) => kind));
  return starters.filter((starter) => [...kindsOf(starter, pictures)].every((kind) => may.has(kind)));
}

/** Starters have looks of their own, so a translation that shows the original's design takes none. */
export const takesStarters = (doc: DesignDocument, mayDesign: boolean): boolean => mayDesign && !doc.follows;

type Looks = NonNullable<OwnDesign["parts"]>;

/** The same parts with anchors nothing on the page has, and their links after them. */
function withFreeAnchors(parts: DesignedPart[], looks: Looks, taken: ReadonlySet<string>): { parts: DesignedPart[]; looks: Looks } {
  const names = new Map<string, string>();
  for (const { anchor } of Object.values(looks)) {
    if (anchor !== undefined && taken.has(anchor)) {
      let number = 2;
      while (taken.has(`${anchor}-${number}`)) {
        number += 1;
      }
      names.set(anchor, `${anchor}-${number}`);
    }
  }
  if (names.size === 0) {
    return { parts, looks };
  }
  const renamed = <Value>(value: Value): Value => JSON.parse(JSON.stringify(value), (key, one: unknown) => (key === "anchor" && typeof one === "string" ? (names.get(one) ?? one) : one)) as Value;
  return { parts: renamed(parts), looks: renamed(looks) };
}

export interface Insertion {
  command: Command;
  /** The parts that come directly to `place`. */
  ids: string[];
}

/**
 * What puts `starter` in. A whole page brings its own settings where it is the whole page: where
 * nothing is there yet, or in the place of all of it (`replace`).
 */
export function insertion(doc: DesignDocument, starter: Starter, { place, replace = false, newId, pictures, words }: { place: Place; replace?: boolean; newId: () => string; pictures: Pictures; words: Translate }): Insertion {
  const alone = replace || doc.top.length === 0;
  const main = alone && starter.page?.hide_title === true;
  const { parts, design } = made(starter, newId, pictures, words, main);
  const taken = new Set(replace ? [] : [...doc.entries.values()].flatMap(({ anchor }) => anchor ?? []));
  const free = withFreeAnchors(parts, design.parts ?? {}, taken);
  const page = without(design.page ?? {}, "styles");
  const commands: Command[] = [
    ...(replace && doc.top.length > 0 ? [{ do: "remove" as const, ids: [...doc.top] }] : []),
    { do: "insert", place: alone ? { parent: null, slot: 0, index: 0 } : place, parts: free.parts, design: free.looks },
    ...(alone && Object.keys(page).length > 0 ? [{ do: "set_page" as const, values: page }] : []),
  ];
  return { command: { do: "together", name: "starter", commands }, ids: parts.map(({ id }) => id) };
}
