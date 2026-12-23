/**
 * Keeps the page on the screen from being seen, without taking it down, while it is not known
 * whether it may still be shown (`history-key.ts`): what was typed there is not lost. The
 * stylesheet hides everything (`html[data-held]`) but a notice, which comes after a moment, says
 * that the server is being asked, and offers to ask again: so the page is never blank. It needs no
 * code that would have to be fetched first.
 *
 * The focus is given up first and given back in the end. A page on its way into the back/forward
 * cache that is hidden with a field in use has something to report once it is frozen, and Chromium
 * then throws it out, with what was typed, about every second time.
 */
import { fallbackMessages } from "./messages";

/** How long the page stays empty before the notice comes, in milliseconds. */
export const NOTICE_DELAY = 300;

let notice: HTMLDialogElement | null = null;
let timer: number | undefined;
/** What had the focus when the page was hidden. */
let focused: Element | null = null;

export function isHeld(): boolean {
  return document.documentElement.hasAttribute("data-held");
}

/** Let nothing of the page be seen. */
export function hold(): void {
  if (isHeld()) {
    return;
  }
  focused = document.activeElement;
  if (focused instanceof HTMLElement) {
    focused.blur();
  }
  document.documentElement.setAttribute("data-held", "");
}

/** The server is being asked: say so if it takes a while. `retry` asks again. */
export function wait(retry: () => void): void {
  if (notice !== null || timer !== undefined) {
    return;
  }
  timer = window.setTimeout(() => {
    timer = undefined;
    const messages = fallbackMessages();
    const text = document.createElement("p");
    text.id = "held-page";
    text.textContent = messages.format("app-held-page");
    const button = document.createElement("button");
    button.type = "button";
    button.className = "btn btn--primary";
    button.textContent = messages.format("app-held-retry");
    button.addEventListener("click", retry);
    notice = document.createElement("dialog");
    // The stylesheet shows it whether open or not: Escape cannot leave a blank page.
    notice.className = "dialog held-page";
    notice.setAttribute("aria-labelledby", text.id);
    notice.append(text, button);
    document.body.append(notice);
    // Above a dialog of the page, which would leave everything else without effect.
    notice.showModal();
  }, NOTICE_DELAY);
}

/** Show the page again, as it was. */
export function release(): void {
  window.clearTimeout(timer);
  timer = undefined;
  document.documentElement.removeAttribute("data-held");
  notice?.close();
  notice?.remove();
  notice = null;
  // Unless the page that came has put it somewhere.
  if (focused instanceof HTMLElement && focused.isConnected && document.activeElement === document.body) {
    focused.focus({ preventScroll: true });
  }
  focused = null;
}
