/**
 * What only some documents of packages show, each fetched when a page has it. They are drawn with
 * the components of the Page Designer (`parts/active`, `parts/basic`), so both look and work alike.
 */
import { chunk, icons } from "../parts/basic/chunk";

export const slides = chunk(() => import("./SlidesView"));
export const compare = chunk(() => import("./CompareView"));
export const countdown = chunk(() => import("./CountdownView"));
export const floating = chunk(() => import("./FloatingView"));

/** Before a page with documents is drawn: the further chunks its props (as JSON) call for. Quotes in a text are escaped, so only keys and whole values match. */
export async function prepareDocuments(text: string): Promise<void> {
  await Promise.all([
    text.includes('"type":"slides"') && slides.load(),
    text.includes('"type":"compare"') && compare.load(),
    text.includes('"type":"countdown"') && countdown.load(),
    text.includes('"type":"floating"') && floating.load(),
    /"type":"(slides|countdown|floating)"/.test(text) && icons.load(),
  ]);
}
