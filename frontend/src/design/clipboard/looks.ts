/** The whole look of a part put in the place of another, as one step: pasting a look, taking it away, restoring a version. */
import type { AreaStyles, Command, LookState, PartDesign, StyleTarget } from "../../types/design";
import { lookAt, stylesOf } from "../store/commands";
import { areasOf, type DesignDocument } from "../store/document";

const STATES: readonly (LookState | undefined)[] = [undefined, "hover", "focus", "active", "selected"];

/** Every place in `styles` that has a look: the state and the device. */
function placesIn(styles: AreaStyles | undefined): Pick<StyleTarget, "state" | "device">[] {
  return STATES.flatMap((state) => {
    const own = state === undefined ? styles : styles?.[state];
    return own === undefined ? [] : [{ state }, ...Object.keys(own.at ?? {}).map((device) => ({ state, device }))];
  });
}

/** The commands that make the look of one area of part `id` (`null`: the page) exactly `next`. */
export function areaCommands(doc: DesignDocument, id: string | null, area: string, next: AreaStyles | undefined): Command[] {
  const now = stylesOf(doc, id, area);
  const places = new Map([...placesIn(now), ...placesIn(next)].map((place) => [JSON.stringify([place.state, place.device]), place]));
  return [...places.values()].flatMap(({ state, device }): Command[] => {
    const at = { ...(state === undefined ? {} : { state }), ...(device === undefined ? {} : { device }) };
    const before = lookAt(now, at) ?? {};
    const after = lookAt(next, at) ?? {};
    const values = { ...Object.fromEntries(Object.keys(before).map((name) => [name, null])), ...after };
    return Object.keys(values).length === 0 ? [] : [{ do: "set_style", target: { part: id, area, ...at }, values }];
  });
}

/** The commands that give part `id` the look `next` and no other. */
export function lookCommands(doc: DesignDocument, id: string, next: Pick<PartDesign, "shared" | "styles">): Command[] {
  const node = doc.nodes.get(id);
  if (node === undefined) {
    return [];
  }
  const entry = doc.entries.get(id);
  const areas = new Set([...areasOf(node.part.kind), ...Object.keys(entry?.styles ?? {})]);
  return [
    ...(entry?.shared === undefined && next.shared === undefined ? [] : [{ do: "set_part" as const, id, values: { shared: next.shared ?? null } }]),
    ...[...areas].flatMap((area) => areaCommands(doc, id, area, next.styles !== undefined && Object.hasOwn(next.styles, area) ? next.styles[area] : undefined)),
  ];
}
