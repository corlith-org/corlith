/**
 * The wording of the page that comes. A document is loaded with the catalogue of its page, which is
 * for most pages without what only some show (`wants_whole` in corlith-kernel's
 * `language::interface`). A page that shows some of that says so (`wholeWording`), and its version
 * names the whole: `<assets>~<hash>`, the same for all pages of its language and scope. When this
 * document has only the part, the whole is fetched before the page is drawn, and is there for good.
 */
import type { Page } from "@inertiajs/core";
import { fetchCatalogue, type Messages } from "./messages";

/** Milliseconds before what did not arrive is asked for once more. */
export const AGAIN_AFTER = 400;

/** Milliseconds the document is given to load, which somebody may refuse who has typed something. */
const LOADS_WITHIN = 10_000;

const after = (milliseconds: number) => new Promise((done) => setTimeout(done, milliseconds));

/** Do `what`, and once more after a moment when it fails. */
export async function twice<T>(what: () => Promise<T>): Promise<T> {
  try {
    return await what();
  } catch {
    await after(AGAIN_AFTER);
    return what();
  }
}

/** Load the document of the page at `url`, which after Back or Forward is this tab's address already. */
function loadDocument(url: string): void {
  const { href, pathname, search } = new URL(url, window.location.href);
  if (pathname + search === window.location.pathname + window.location.search) {
    window.location.reload();
  } else {
    window.location.href = href;
  }
}

/**
 * What to wait for before a page is drawn: that `messages`, fetched from `href` with the document,
 * have all it shows. When the rest does not come the document is loaded instead (`load`). Should
 * this one still be there after that, the answer is `false`: the page is not to be drawn, for it
 * would show the names of messages.
 */
export function wholeWording(messages: Messages, href: string | null, load = loadDocument, within = LOADS_WITHIN): (page?: Page) => Promise<boolean> {
  let held = href;
  let latest: Page | undefined;
  return async (page) => {
    latest = page;
    if (page === undefined || held === null || !("wholeWording" in page) || page.wholeWording !== true) {
      return true;
    }
    // Only the hash is taken from the page, and only if it is one.
    const hash = /~([0-9a-f]{16})$/.exec(page.version ?? "")?.[1];
    const whole = held.replace(/[^.]+(?=\.json$)/, hash ?? "");
    if (whole === held) {
      return true;
    }
    try {
      if (hash === undefined) {
        throw new Error("the page names no catalogue");
      }
      messages.data = await twice(() => fetchCatalogue(whole));
      held = whole;
    } catch (error) {
      // One that Back or Forward has overtaken is not drawn anyway.
      if (latest === page) {
        console.error(error);
        load(page.url);
        await after(within);
        return false;
      }
    }
    return true;
  };
}
