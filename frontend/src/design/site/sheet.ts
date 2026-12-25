/**
 * The site's styles on the canvas before they are saved: the names a design may use, with the
 * site's values, and the shared styles. Visitors get the server's own sheet.
 */
import { compileShared, Refusal, TABLE, type Property } from "../compile/compile";
import { dashed, declaration } from "../compile/table";
import type { Device, SiteStyles } from "../../types/design";
import { ownScale } from "./scales";

const as = (value: Property["value"]): Property => ({ name: "site", group: "", for: [], css: "{}", value });
/** `value` as CSS; `null` when the table would not take it. */
function written(value: unknown, type: Property["value"]): string | null {
  try {
    return declaration(TABLE, as(type), value);
  } catch (error) {
    if (error instanceof Refusal) {
      return null;
    }
    throw error;
  }
}

const FONT_SIZE = TABLE.properties.find(({ name }) => name === "font_size")?.value ?? "extent";

/** Every custom property a design may name, the site's values over the table's. */
export function siteVariables(site: SiteStyles): [string, string][] {
  const all = new Map<string, string>();
  for (const [scale, steps] of Object.entries(TABLE.scales)) {
    for (const [name, css] of Object.entries(steps)) {
      all.set(`--corlith-${scale}-${dashed(name)}`, css);
    }
  }
  const put = (name: string, css: string | null) => {
    if (css !== null) {
      all.set(name, css);
    }
  };
  for (const { name, colour } of site.colours) {
    put(`--corlith-colour-${dashed(name)}`, written(colour, { type: "colour" }));
  }
  for (const { name, family } of site.fonts) {
    // A family's name is quoted, and nothing that could end the quotes is taken.
    put(`--corlith-family-${dashed(name)}`, /^[\p{L}\p{N} _-]+$/u.test(family) ? `"${family}"` : null);
  }
  for (const { name, scale, length } of site.sizes) {
    put(`--corlith-${scale}-${dashed(name)}`, written(length, "extent"));
  }
  for (const { name, font, look } of site.type_styles) {
    const start = ownScale(name);
    const size = written(look.font_size ?? start.look.font_size, FONT_SIZE);
    const family = written(font, { type: "font" });
    const line = written(look.line_height ?? start.look.line_height, { type: "number", min: 500, max: 4000 });
    put(`--corlith-type-${dashed(name)}`, size === null || family === null || line === null ? null : `${look.font_weight ?? start.look.font_weight ?? 400} ${size}/${line} ${family}`);
  }
  return [...all];
}

export function siteSheet(site: SiteStyles, devices: readonly Device[]): string {
  const variables = siteVariables(site).map(([name, css]) => `${name}:${css}`).join(";");
  let shared = "";
  try {
    shared = compileShared(site.shared, devices);
  } catch (error) {
    if (!(error instanceof Refusal)) {
      throw error;
    }
  }
  return `.corlith-site{${variables}}${shared}`;
}
