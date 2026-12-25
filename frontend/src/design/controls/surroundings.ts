/** What the controls know of the site and the page they are used on. */
import { createContext, useContext } from "react";
import { TABLE } from "../compile/compile";
import type { SiteStyles } from "../../types/design";
import { BUILT_IN, type Palette } from "./colours";

export interface Surroundings {
  site: SiteStyles;
  palette: Palette;
  /** Which side a line begins on, on the page being designed: "start" is said as left or right. */
  rightToLeft: boolean;
  /** Pictures the page already has, to be used again. */
  pictures: readonly string[];
}

export const NO_SITE: SiteStyles = { version: 1, colours: [], fonts: [], type_styles: [], sizes: [], shared: [], elements: {}, devices: TABLE.devices };
const Context = createContext<Surroundings>({ site: NO_SITE, palette: { tokens: BUILT_IN, site: [] }, rightToLeft: false, pictures: [] });
export const SurroundingsProvider = Context.Provider;
export const useSurroundings = () => useContext(Context);

/** The names of a scale: the table's own steps, then those the site adds. `title` is null for the table's. */
export function namesOf(scale: string, site: SiteStyles): { name: string; title: string | null }[] {
  const own = scale === "type" ? site.type_styles : site.sizes.filter((size) => size.scale === scale);
  const built = Object.keys(TABLE.scales[scale] ?? {}).map((name) => ({ name, title: own.find((one) => one.name === name)?.title ?? null }));
  return [...built, ...own.filter(({ name }) => !built.some((one) => one.name === name)).map(({ name, title }) => ({ name, title }))];
}
