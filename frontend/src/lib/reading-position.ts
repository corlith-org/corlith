/**
 * Where a keyboard and a screen reader are after a visit that did not load a document. The browser
 * itself would leave them on the link that was followed, which is in the menu or gone, and say
 * nothing. So another page begins at its main region, named by its heading: that is read out, and
 * the next Tab goes to the page's first control.
 *
 * On the same page (a filter, a form that was saved) the focus stays where it is, unless what had it
 * is gone, as the row of a thing that was deleted.
 */
import { router } from "@inertiajs/react";
import { isHeld } from "./held-page";
import { pathOf } from "./url";

/** Once the page that came is drawn. */
function drawn(then: () => void): void {
  requestAnimationFrame(() => setTimeout(then));
}

/** Put the reading position at the start of the page. */
function begin(): void {
  const main = document.getElementById("main");
  if (main === null) {
    return;
  }
  const heading = main.querySelector("h1")?.textContent;
  if (heading) {
    main.setAttribute("aria-label", heading);
  } else {
    main.removeAttribute("aria-label");
  }
  main.focus({ preventScroll: true });
}

/** Follow the visits of this document, whose first page the browser has loaded itself, until told to stop. */
export function watchReadingPosition(): () => void {
  let path = window.location.pathname;
  let before: Element | null = document.activeElement;
  const stops = [
    router.on("start", () => {
      before = document.activeElement;
    }),
    router.on("navigate", ({ detail: { page } }) => {
      const moved = pathOf(page.url) !== path;
      path = pathOf(page.url);
      drawn(() => {
        const active = document.activeElement;
        const lost = active === null || active === document.body;
        // What the page itself put the focus on stays: its first field, a question it asks.
        const taken = !lost && active !== before && active.closest("#main, dialog") !== null;
        if (!isHeld() && !taken && (moved || (lost && before !== document.body))) {
          begin();
        }
        before = active;
      });
    }),
  ];
  return () => {
    for (const stop of stops) {
      stop();
    }
  };
}
