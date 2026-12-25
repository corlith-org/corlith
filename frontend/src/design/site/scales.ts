/** The table's own steps as values that can be edited: `1.5rem` as a length, a `font` line as a type style. */
import { TABLE } from "../compile/compile";
import type { Length, SiteStyles, Unit } from "../../types/design";

export type TypeStyle = SiteStyles["type_styles"][number];

function length(css: string): Length | null {
  const found = /^([\d.]+)(px|rem|em)$/.exec(css);
  return found === null ? null : { length: Math.round(Number(found[1]) * 1000), unit: found[2] as Unit };
}

/** The length a step of the table begins with. */
export function ownLength(scale: "size" | "radius", name: string): Length {
  return length(TABLE.scales[scale]?.[name] ?? "") ?? { length: 1000, unit: "rem" };
}

const PLAIN: Omit<TypeStyle, "name" | "title"> = { font: { token: "body" }, look: { font_size: { length: 1000, unit: "rem" }, font_weight: 400, line_height: 1500 } };

/** The look a type style of the table begins with; a plain text's for the site's own. */
export function ownScale(name: string): Omit<TypeStyle, "name" | "title"> {
  const [, weight, size, line, family] = /^(\d+) (\S+)\/([\d.]+) (.+)$/.exec(TABLE.scales.type?.[name] ?? "") ?? [];
  const font_size = length(size ?? "");
  return weight === undefined || font_size === null ? PLAIN : { font: { token: family?.includes("heading") === true ? "heading" : "body" }, look: { font_size, font_weight: Number(weight), line_height: Math.round(Number(line) * 1000) } };
}
