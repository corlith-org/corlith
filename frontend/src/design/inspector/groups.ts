/**
 * Which settings come first. A part shows a handful at once; the rest wait in groups, and within a
 * group what is seldom used, or does nothing as the part is now, waits behind one more press.
 * Nothing is ever left out: a property this file does not name is in its group of the table.
 */
import { TABLE, type Property } from "../compile/compile";
import type { DesignedKind, Look, LookState } from "../../types/design";
import { typeOf } from "../controls/types";

/** Whether an area that takes `groups` (of the table's `kinds`) takes the property. */
export const takes = (property: Property, groups: readonly string[]) => property.for.some((group) => groups.includes(group));

/** What people reach for first, by what is selected. */
const FIRST: Record<string, readonly string[]> = {
  page: ["background", "text_colour", "padding"],
  text: ["type", "font_size", "text_colour", "text_align"],
  holder: ["layout", "gap", "padding", "background"],
  button: ["background", "text_colour", "padding", "radius"],
  letter: ["drop", "font_size", "text_colour", "font"],
  picture: ["picture_fit", "picture_point", "radius"],
  image: ["width", "align_self", "shadow"],
  separator: ["border_colour", "border_width", "width"],
  spacer: ["height"],
  icon: ["font_size", "text_colour", "background"],
  other: ["width", "padding", "background"],
};
/** While a state is chosen: what changes when a part is pointed at. */
const FIRST_OF_STATE = ["text_colour", "background", "border_colour", "shadow", "transform"];

export function firstOf(kind: DesignedKind | "page" | null, groups: readonly string[], state: LookState | undefined): readonly string[] {
  if (state !== undefined) {
    return FIRST_OF_STATE;
  }
  const own = kind === null ? undefined : FIRST[kind];
  return own ?? FIRST[groups.includes("holder") ? "holder" : groups.includes("picture") ? "picture" : groups.includes("text") ? "text" : groups.includes("letter") ? "letter" : "other"] ?? [];
}

/** The order of the groups; one the table gains later is put at the end. */
const ORDER = ["layout", "text", "picture", "background", "space", "size", "border", "place", "effects"];
export const groupsOf = (properties: readonly Property[]) => {
  const names = [...new Set(properties.map(({ group }) => group))];
  return [...ORDER.filter((name) => names.includes(name)), ...names.filter((name) => !ORDER.includes(name))];
};

const SELDOM = new Set([
  "grid_rows", "grid_flow", "cells", "lines", "order", "shrink", "basis", "row_span", "stack", "min_width", "max_height", "word_spacing", "text_line", "text_wrap", "text_columns", "text_direction", "list_mark",
  "text_outline", "text_shadow", "text_fill", "backdrop", "blend", "anchor_point", "proportion", "overflow", "spread_self",
]);

/** What the part and the one around it are arranged as: some settings only do something in a row or a grid. */
export interface Arrangement {
  /** `layout` of the area itself. */
  own: Look["layout"] | undefined;
  /** `layout` of what it is in. */
  around: Look["layout"] | undefined;
  /** Whether it is a list. */
  list?: boolean;
}
const isLine = (layout: Look["layout"] | undefined) => layout !== undefined && layout !== "block" && layout !== "grid";

/** Whether the property waits behind "More settings" of its group. */
export function isSeldom(name: string, { own, around, list = false }: Arrangement): boolean {
  switch (name) {
    case "grid_columns":
      return own !== "grid";
    case "align":
    case "spread":
      return own === undefined || own === "block";
    case "wrap":
      return own !== "row" && own !== "row_reverse";
    case "column_span":
      return around !== "grid";
    case "grow":
    case "align_self":
      return !isLine(around) && !(name === "align_self" && around === "grid");
    case "list_mark":
      return !list;
    default:
      return SELDOM.has(name);
  }
}

/** The properties of an area, for a state: only what may differ there. */
export function propertiesFor(groups: readonly string[], state: LookState | undefined): Property[] {
  return TABLE.properties.filter((property) => takes(property, groups) && (state === undefined || property.states !== false) && !(state === "focus" && property.focus === false));
}

/** Whether the person may set all of the property, or which of its choices they may not. */
export function refusedChoices(property: Property, may: (permission: string) => boolean): { all: boolean; choices: readonly string[] } {
  const { permission } = property;
  if (permission === undefined) {
    return { all: false, choices: [] };
  }
  if (typeof permission === "string") {
    return { all: !may(permission), choices: [] };
  }
  return { all: false, choices: Object.entries(permission).filter(([, needed]) => !may(needed)).map(([choice]) => choice) };
}

/** The kinds a film or a slideshow may be behind: its pause button has a place in them. */
export const mayMove = (kind: DesignedKind | "page" | null) => kind === "box" || kind === "group" || kind === "columns";

/** Without `forms` of a background the value has none of. */
function withoutForms(ref: Property["value"], forms: readonly string[], now: unknown): Property["value"] {
  const layers = typeOf(ref);
  const of = layers.type === "layers" ? typeOf(layers.of) : null;
  if (layers.type !== "layers" || of?.type !== "one_of") {
    return ref;
  }
  const there = (form: string) => Array.isArray(now) && now.some((layer) => typeof layer === "object" && layer !== null && form in layer);
  return { ...layers, of: { ...of, variants: Object.fromEntries(Object.entries(of.variants).filter(([form]) => !forms.includes(form) || there(form))) } };
}
/** The type of a background where nothing may move. */
export const stillType = (ref: Property["value"], now: unknown) => withoutForms(ref, ["film", "slideshow"], now);

/** The property's value type without the choices that may not be made; one already made stays to be seen. */
export function allowedType(property: Property, refused: readonly string[], now: unknown): Property["value"] {
  const type = typeOf(property.value);
  if (refused.length === 0 || type.type !== "choice") {
    return property.value;
  }
  return { ...type, choices: Object.fromEntries(Object.entries(type.choices).filter(([name]) => name === now || !refused.includes(name))) };
}
