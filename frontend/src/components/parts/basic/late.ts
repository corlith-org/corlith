/**
 * What pages fetch only when they need it: all that every page carries of the designed parts. Keep
 * it small, and import nothing here but types.
 */
import type * as Designed from ".";
import type * as Pictures from "./Picture";
import type * as Groups from "../../ListingGroups";

/** The render service has them all at hand (`atHand.ts`); in the browser {@link partsOf} fetches them. */
export const late: { designed?: typeof Designed; pictures?: typeof Pictures; groups?: typeof Groups } = {};

/** In the props of a page some composition of which is shown with a design. */
const STYLED = /"styles":\{"/;

/** Quotes in a text are escaped, so only keys and whole values match. */
const DESIGNED = /"(look|link|icon|small)":\{|"(opens_large|numbers|copies)":true|"file_name":"|"level":0|"colour":"|"(underline|strike|raised|lowered)"|"link":"(tel:|#)|"part":"(?!paragraph|heading|list"|quote|code|separator"}|media|embed|columns|group|table)/;

/**
 * Whether a composition is drawn as a designed one: it has a design (`styles`), or a part only
 * designed pages have. A design of plain parts counts, or adding a box would change every heading.
 */
export const isDesigned = (parts: unknown, styles?: unknown): boolean => styles !== undefined || DESIGNED.test(JSON.stringify(parts));

/**
 * Fetches what the parts among a page's `props` are drawn with, before the page is drawn: so what
 * the server drew is taken over as it is, and a visit within the site shows a whole page. A page
 * without a design, pictures in several sizes or a listing's groups fetches nothing. The designer's canvas has them all
 * at hand (`atHand.ts`), since any part may be added there at any time.
 */
export async function partsOf(props: unknown, doc: Document): Promise<void> {
  const text = JSON.stringify(props ?? 0);
  await Promise.all([
    /"groups":\{/.test(text) && import("../../ListingGroups").then((module) => (late.groups = module)),
    /"rendition_sizes":|"small":\{|"loads":"/.test(text) && import("./Picture").then((module) => (late.pictures = module)),
    (STYLED.test(text) || DESIGNED.test(text)) && import(".").then((module) => module.prepare(text, doc).then(() => (late.designed = module))),
  ]);
}
