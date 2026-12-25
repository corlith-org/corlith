import { use } from "react";

/** A module only some pages need. */
export interface Chunk<Module> {
  loaded: Module | undefined;
  /** Fetches it; fails when it cannot be reached, and the next call tries again. */
  load: () => Promise<Module>;
  /** For {@link useChunk}: the same promise each time, which never fails. */
  arrival: () => Promise<Module>;
}

export function chunk<Module>(get: () => Promise<Module>): Chunk<Module> {
  let arrival: Promise<Module> | undefined;
  const made: Chunk<Module> = {
    loaded: undefined,
    load: () => (made.loaded === undefined ? get().then((module) => (made.loaded = module)) : Promise.resolve(made.loaded)),
    arrival: () =>
      (arrival ??= made.load().catch(() => {
        arrival = undefined;
        return new Promise<Module>(() => undefined);
      })),
  };
  return made;
}

/** The chunk's module. Pages have theirs before they are drawn ({@link prepare}); elsewhere the nearest `<Suspense>` waits. */
export function useChunk<Module>(wanted: Chunk<Module>): Module {
  return wanted.loaded ?? use(wanted.arrival());
}

/** Kinds few designed pages have. */
export const film = chunk(() => import("./film"));
export const lines = chunk(() => import("./lines"));
export const gallery = chunk(() => import("./gallery"));
export const places = chunk(() => import("./places"));
/** Icons by themselves or in a list, and notices. */
export const signs = chunk(() => import("./signs"));
/** Code with a title, drawn lines between parts, and drawn edges. */
export const details = chunk(() => import("./details"));
export const icons = chunk(() => import("./icons"));
export const moreIcons = chunk(() => import("./more-icons"));
/** What opens or slides, what turns or lies aside, and values that move. */
export const holders = chunk(() => import("../active/holders"));
export const accordion = chunk(() => import("../active/accordion"));
export const asides = chunk(() => import("../active/asides"));
export const values = chunk(() => import("../active/values"));
export const chart = chunk(() => import("../active/chart"));
export const moments = chunk(() => import("../active/moments"));
export const arrive = chunk(() => import("../active/arrive"));
export const tilt = chunk(() => import("../active/tilt"));
/** The parts that show what the site holds. */
export const live = chunk(() => import("../live"));
export const listing = chunk(() => import("../live/listing"));
/** What packages answer with. */
export const documents = chunk(() => import("../../UiDocumentView"));
export const moving = chunk(() => import("./Moving"));
/** The large view, fetched when it is first opened. */
export const viewer = chunk(() => import("./Viewer"));

/**
 * Puts the parts' stylesheet, which the server writes inside the page's root element, in the head
 * too, and waits until it is there. When React finds a difference between its page and the
 * server's (a date the browser writes otherwise is enough), it empties the root and draws again,
 * and would leave the page without it: for good, or until the one in the head has come.
 */
async function keepSheets(doc: Document): Promise<void> {
  const come: Promise<void>[] = [];
  for (const sheet of doc.body.querySelectorAll<HTMLLinkElement>('link[data-precedence="parts"]')) {
    if (!Array.from(doc.head.querySelectorAll("link")).some((link) => link.href === sheet.href)) {
      const kept = sheet.cloneNode() as HTMLLinkElement;
      come.push(
        new Promise((done) => {
          for (const end of ["load", "error"]) {
            kept.addEventListener(end, () => { done(); }, { once: true });
          }
        }),
      );
      doc.head.append(kept);
    }
  }
  await Promise.all(come);
}

/** An icon chosen on the page that is not one of `USUAL` in `icons.tsx`. */
export const ANOTHER = /"(?:icon|between)":\{"name":"(?!(?:(?:arrow|chevron)-[a-z]+|check|cross|menu|minus|pause|pin|play|plus|search|star)")/;

/** Before a designed page is drawn in `doc`: the further chunks its props (as JSON) call for. */
export async function prepare(text: string, doc: Document): Promise<void> {
  await Promise.all([
    keepSheets(doc),
    /"part":"(video|audio)"/.test(text) && film.load(),
    /"part":"(gallery|compare)"/.test(text) && gallery.load(),
    text.includes('"part":"shape_text"') && lines.load(),
    text.includes('"part":"map"') && places.load(),
    /"part":"(icon|icon_list|notice)"/.test(text) && signs.load(),
    /"(edges|pattern)":\{|"part":"(separator|code)",/.test(text) && details.load(),
    /"part":"(menu|terms|search|trail|site|item|piece)"/.test(text) && live.load(),
    text.includes('"part":"listing"') && listing.load(),
    text.includes('"part":"piece"') && documents.load().then(({ prepareDocuments }) => prepareDocuments(text)),
    /"(icon|film|slideshow)":\{|"closes":true|"layout":"ticker"|"between":\{|"part":"(video|map|icon_list|menu|search|accordion|slides|flip|side_panel|rating|changing_text)"/.test(text) && icons.load(),
    ANOTHER.test(text) && moreIcons.load(),
    /"(film|slideshow)":\{/.test(text) && moving.load(),
    /"part":"(tabs|slides)"/.test(text) && holders.load(),
    text.includes('"part":"accordion"') && accordion.load(),
    /"part":"(flip|side_panel|hint)"/.test(text) && asides.load(),
    /"part":"(counter|progress|rating)"/.test(text) && values.load(),
    text.includes('"part":"chart"') && chart.load(),
    /"part":"(countdown|changing_text)"/.test(text) && moments.load(),
  ]);
}
