/**
 * The key of this tab's encrypted history, forgotten together with those of the browser's other
 * tabs. The client library keeps the pages of the administration, and what the site shows a
 * signed-in account, encrypted in the browser's history; the key is the tab's own
 * (`sessionStorage`), and a page it cannot decrypt is asked of the server. So when somebody signs
 * out in one tab, or the server orders a tab to clear its history (`clearHistory`: at a sign-in,
 * a sign-out, a session found ended), every other tab forgets its key too, and Back or Forward
 * there asks the server.
 *
 * Two things tell them. A message reaches the tabs that run. A mark in `localStorage`, another one
 * each time (`nextMark`), is for a tab that did not hear it (frozen, in the back/forward cache,
 * discarded) or that was copied from one that had not: each tab keeps, beside its key, the mark it
 * last acted on, and compares the two when it starts, wakes, goes through its history, asks the
 * server for a page and has shown one. Where nobody signed in or out there is no mark, and nothing
 * is stored. A tab that is told forgets its key, tells nobody and asks the server for nothing, so
 * what is on the screen stays, and tabs cannot set each other off.
 *
 * The library saves the page on the screen in the history again, under a new key, whenever its
 * remembered state or the address' fragment changes, also while the next page's code loads. So a
 * tab that was told stays *stale*, and forgets again, until a page the server made afterwards has
 * taken that one's place on the screen and in the history. Only then is that page saved once more,
 * under a key no older page was saved under (fifty-sixth review AW1).
 *
 * The browser itself keeps pages too, whole documents of them: in its back/forward cache, scripts
 * and state included, and, where it does not heed `no-store`, on disk. A private page that comes
 * from either is not drawn before it is known that nobody signed out since (fifty-eighth review
 * AY1). A private page goes into the back/forward cache with its channel open: Chromium throws a
 * page out when a message for it comes, so after a sign-out there is none to come back (sixtieth
 * review BA1). One that was on the screen then gets its message from the document that follows it
 * in the tab (`readyExit`). Elsewhere the mark tells, against the one its own document last acted
 * on, which froze with it: so it is hidden when it is left, and is there again at once, as it was,
 * or asked of the server. That cannot take back the last picture drawn before it was left, which a
 * browser may show for a frame. For a document loaded by Back or Forward its entry in the history
 * tells it: drawn if the tab's key opens that and it is of the same account, else loaded again from
 * the server.
 *
 * A page held back keeps what was typed there only for the account it was made for. For anybody
 * else, nobody included, the document is loaded again (sixtieth review BA2): the frame around the
 * page outlives it, and holds a search box and the question for a password.
 */
import type { Page } from "@inertiajs/core";
import { router } from "@inertiajs/react";
import { hold, isHeld, release, wait } from "./held-page";

/** The channel's name, and that of the mark in either storage. */
export const HISTORY_MARK = "corlith.history";

/** Where a page that was told while it was on the screen says by which channel it can be thrown out. */
const LEFT = `${HISTORY_MARK}.left`;

/** When the page that was left is sent its message once more, in milliseconds. */
export const ONCE_MORE = 100;

/** How far one mark may be from the one before. */
const MARK_STEP = 100;

let channel: BroadcastChannel | null = null;
/** The channel of its own by which this document can be thrown out of the back/forward cache. */
let exit: BroadcastChannel | null = null;
/** The mark this tab last acted on; empty for none. */
let acted = "";
/** Stale: told since the server made the page on the screen. */
let told = false;
/** The visits that have begun and not ended, and whether each asks for a whole page. */
const underway = new Map<string, boolean>();
/** Those of them whose answer may hold what was shown before this tab was told. */
const late = new Set<string>();
/** The page that came last with a visit's answer, until that visit reports that it is shown. */
let arrived: Page | null = null;
/** The page on the screen is a private one (`isPrivate`). */
let secret = false;
/** Whom the page on the screen was made for (`account`). */
let owner: unknown;
/** Whom the page that is held back was made for. */
let holder: unknown;
/** Its address: an answer that did not count may have taken the tab to another one. */
let address = "";
/** It is still hidden, and the server is being asked for it. */
let asked = false;
/** This document's page is not drawn: it is being found out whether it may be. */
let undrawn = false;

/** Who is signed in on `page`, by the shared props of every page. */
function account(page: Page): unknown {
  const auth = page.props.auth as { user?: { id?: unknown } | null } | undefined;
  return auth?.user?.id;
}

/** Whether `page` was made for an account, or is kept encrypted: not for whoever comes after. */
function isPrivate(page: Page): boolean {
  return page.encryptHistory === true || account(page) !== undefined;
}

/** `page` is the one on the screen. */
function onScreen(page: Page | undefined): void {
  secret = page !== undefined && isPrivate(page);
  owner = page && account(page);
  readyExit();
}

/**
 * `page` is on the screen in the place of the one held back, if any is: show it to whom that was
 * made for, and load the document again for anybody else.
 */
function unveil(page: Page): void {
  if (!isHeld()) {
    return;
  }
  if (account(page) === holder) {
    release();
    asked = false;
    readyExit();
  } else {
    window.location.reload();
  }
}

/**
 * Whether this tab can keep the key of a page: without one the client library never finishes the
 * visit to an encrypted page.
 */
function canKeepKey(): boolean {
  const probe = `${HISTORY_MARK}.probe`;
  try {
    window.sessionStorage.setItem(probe, "1");
    window.sessionStorage.removeItem(probe);
    return true;
  } catch {
    return false;
  }
}

/** Whether this tab can compare marks at all. */
function canCompare(): boolean {
  try {
    window.localStorage.getItem(HISTORY_MARK);
    return true;
  } catch {
    return false;
  }
}

/** The mark in `storage`; empty when there is none, or the browser refuses storage. */
function mark(storage: "localStorage" | "sessionStorage"): string {
  try {
    return window[storage].getItem(HISTORY_MARK) ?? "";
  } catch {
    return "";
  }
}

function setMark(storage: "localStorage" | "sessionStorage", value: string): void {
  try {
    if (value === "") {
      window[storage].removeItem(HISTORY_MARK);
    } else {
      window[storage].setItem(HISTORY_MARK, value);
    }
  } catch {
    // Refused or full: the message alone tells the tabs that run.
  }
}

/**
 * A mark that differs from the last ones: a count, not a random value (fifty-sixth review AW3). It
 * names nobody, but says about how often somebody signed in or out in this browser. It goes on from
 * the highest number known here, so a tab that slept finds another one than its own. The step is
 * random because a plain count could come to the same number twice: when two tabs raise it at the
 * same moment, or when the storage was cleared and the count starts again. Never empty, which means
 * that there is no mark.
 */
function nextMark(): string {
  const known = [mark("localStorage"), acted].map(Number).filter((count) => Number.isSafeInteger(count) && count > 0);
  return String(Math.max(0, ...known) + 1 + Math.floor(Math.random() * MARK_STEP));
}

function forget(): void {
  try {
    router.clearHistory();
  } catch {
    // No storage, so no key: only the pages fetched ahead are left to drop.
    router.flushAll();
  }
  readyExit();
}

/** Somebody signed out, here or in another tab. Whatever a message holds, this is all it does. */
function hear(): void {
  told = true;
  acted = mark("localStorage");
  for (const id of underway.keys()) {
    late.add(id);
  }
  forget();
}

/** Forget the key if this tab missed a message, or has been told and still shows an older page. */
function check(): void {
  if (mark("localStorage") !== acted) {
    hear();
  } else if (told) {
    forget();
  }
}

/** No page made before this tab was told is left on its screen. */
function settle(): void {
  told = false;
  setMark("sessionStorage", acted);
  readyExit();
}

/**
 * A visit reports that its answer is shown, and `page` is what is on the screen. The library reports
 * it also when another page took the screen while the answer's code was loading, so the two are
 * compared (fifty-eighth review AY3).
 */
function shown(page: Page, visitId = ""): void {
  check();
  onScreen(page);
  const applied = arrived?.props === page.props;
  arrived = null;
  if (!applied || !underway.has(visitId) || late.has(visitId)) {
    return;
  }
  unveil(page);
  if (!told || late.size > 0) {
    return;
  }
  settle();
  if (page.encryptHistory === true) {
    // It may share its key with the page before it, saved again meanwhile; that key is forgotten
    // now. The library saves a page again only when something in it changed.
    router.remember(router.restore(HISTORY_MARK) !== true, HISTORY_MARK);
  }
}

function tellOtherTabs(): void {
  setMark("localStorage", nextMark());
  // As it was stored, if it was.
  acted = mark("localStorage");
  try {
    channel?.postMessage("forget");
  } catch {
    // Closed meanwhile: the mark is there.
  }
}

/** Forget the history's key in this tab and in every other of this site and browser. */
export function forgetHistoryEverywhere(): void {
  hear();
  tellOtherTabs();
}

/** When `page`, from the server, orders this tab to clear its history, the others are told. */
function obey(page: Page | undefined): void {
  if (page?.clearHistory === true) {
    told = true;
    forget();
    tellOtherTabs();
  }
}

/** `page`, loaded with its document, is about to be shown: no older page is on this screen. */
export function pageArrives(page: Page | undefined): void {
  check();
  onScreen(page);
  const overtaken = told;
  obey(page);
  if (!overtaken) {
    settle();
  }
}

/**
 * Ask the server for the page that is held back, at its own address: the tab may be at the sign-in
 * page by now, under the cover (sixty-third review BD4). What was typed there stays if it is shown
 * again to the same account. Where the browser refuses storage the document is loaded again
 * (sixtieth review BA4).
 */
function ask(): void {
  wait(ask);
  asked = true;
  readyExit();
  if (undrawn || !canKeepKey()) {
    window.location.reload();
  } else {
    const preserveState = (page: Page) => account(page) === holder;
    router.get(address, {}, { preserveState, preserveScroll: true, replace: true });
  }
}

/** Whether the history says that `page`, loaded by Back or Forward, may be shown in this tab. */
async function mayBeShown(page: Page): Promise<boolean> {
  const state = window.history.state as { page?: unknown } | null;
  // Not encrypted (over plain http nothing is), or not saved yet: it tells nothing.
  if (!(state?.page instanceof ArrayBuffer)) {
    return false;
  }
  try {
    const kept = await router.decryptHistory();
    check();
    return !told && account(kept) === account(page);
  } catch {
    return false;
  }
}

/**
 * `draw` the page this document came with, after `pageArrives`: at once, unless it is a private one
 * loaded by Back or Forward, which a browser may take from its cache without asking.
 */
export async function drawArrived(page: Page | undefined, draw: () => void): Promise<void> {
  const [navigation] = performance.getEntriesByType("navigation") as PerformanceNavigationTiming[];
  if (page !== undefined && isPrivate(page) && navigation?.type === "back_forward") {
    undrawn = true;
    hold();
    if (!(await mayBeShown(page))) {
      ask();
      return;
    }
    undrawn = false;
    release();
  }
  draw();
}

/** This document comes out of the back/forward cache, as it was left. */
function thaw(event: PageTransitionEvent): void {
  if (!isHeld()) {
    return;
  }
  if (!canCompare()) {
    // Nothing can tell: as if it had been told.
    hear();
  }
  if (undrawn || told) {
    // Asked here, whether or not the history is encrypted: the library would only for one that is.
    event.stopImmediatePropagation();
    ask();
  } else {
    release();
  }
}

function closeChannel(): void {
  channel?.close();
  channel = null;
}

function openChannel(): void {
  if (channel !== null) {
    return;
  }
  try {
    channel = new BroadcastChannel(HISTORY_MARK);
    channel.onmessage = hear;
  } catch {
    // Missing, or refused as storage may be: this tab compares marks, if it can.
  }
}

/**
 * A private page that was told while it was on the screen had the message that would throw it out
 * of the back/forward cache too early. So it opens a channel of its own, and the document this tab
 * shows after it sends a message there (`throwOutTheOneLeft`). Nobody needs to listen: that a
 * message comes is enough. It is ready as soon as the page is told, not when it is left: a document
 * out of the back/forward cache is there before this one learns that it is left (sixty-third review
 * BD1). Up to date again, the page is to stay; hidden while the server is asked, it has nothing to
 * show.
 */
function readyExit(): void {
  try {
    if (told && secret && !asked) {
      exit ??= new BroadcastChannel(`${LEFT}.${String(Math.random())}`);
      window.sessionStorage.setItem(LEFT, exit.name);
    } else if (exit !== null) {
      exit.close();
      exit = null;
      window.sessionStorage.removeItem(LEFT);
    }
  } catch {
    // No channels or no storage: it is asked for again when it comes back.
  }
}

function sendTo(name: string): void {
  try {
    const to = new BroadcastChannel(name);
    to.postMessage("");
    to.close();
  } catch {
    // As above.
  }
}

/**
 * The document this tab showed before, if it was told before it was left, is not to come back. It
 * is sent its message at once, and once more: it may not be in the back/forward cache yet.
 */
function throwOutTheOneLeft(): void {
  try {
    const name = window.sessionStorage.getItem(LEFT);
    if (name !== null) {
      window.sessionStorage.removeItem(LEFT);
      sendTo(name);
      window.setTimeout(sendTo, ONCE_MORE, name);
    }
  } catch {
    // As above.
  }
}

/**
 * Keep this tab's key in step with the others'. Call before the client library starts: it reads
 * the key as it does, and its own `popstate` and `pageshow` listeners must come after these.
 */
export function watchHistoryKey(): void {
  acted = mark("sessionStorage");
  check();
  settle();
  openChannel();
  throwOutTheOneLeft();
  window.addEventListener("pagehide", () => {
    if (secret) {
      // Before it freezes: when it is shown again, the browser may draw it before any script runs.
      if (!isHeld()) {
        holder = owner;
        address = window.location.href;
      }
      // Its channel stays open: a message is to throw it out of the back/forward cache.
      hold();
    } else {
      // Nothing to hide, so nothing is to cost a visitor what was typed.
      closeChannel();
    }
  });
  window.addEventListener("pageshow", (event) => {
    if (event.persisted) {
      // What came meanwhile is not to be heard late, as if the page asked for now were older still:
      // the mark tells it.
      closeChannel();
      throwOutTheOneLeft();
    }
    openChannel();
    check();
    if (event.persisted) {
      thaw(event);
    }
  });
  document.addEventListener("visibilitychange", check);
  window.addEventListener("popstate", check);
  router.on("start", ({ detail: { visit } }) => {
    // Told before it began, if only by the mark, its answer is made afterwards.
    check();
    const whole = visit.only.length + visit.except.length === 0;
    underway.set(visit.id, whole);
    // Part of a page is put into the one on the screen, which stays an older one.
    if (!whole) {
      late.add(visit.id);
    }
  });
  router.on("location", () => {
    check();
    // The answer asks for another document, the sign-in page's after a page of the administration.
    // Overtaken, it counts no more than one that is a page: asked once more below (BD4).
    return !(isHeld() && [...late].some((id) => underway.get(id)));
  });
  router.on("finish", ({ detail: { visit } }) => {
    const overtaken = late.delete(visit.id) && underway.get(visit.id) === true;
    underway.delete(visit.id);
    // Somebody signed in or out while the page held back was asked for, so that answer did not
    // count: asked once more, or the page would stay hidden with nothing on its way.
    if (overtaken && visit.completed && isHeld()) {
      ask();
    }
  });
  router.on("beforeUpdate", ({ detail: { page } }) => {
    arrived = page;
    obey(page);
  });
  router.on("navigate", ({ detail: { page, type } }) => {
    onScreen(page);
    // Back or Forward while a page is held: what the history could still show, told as this tab is,
    // is a visitor's page, or one that was never encrypted.
    if (type === "history" && isHeld()) {
      if (secret) {
        address = window.location.href;
        ask();
      } else {
        unveil(page);
      }
    }
  });
  // One of the two follows once the page is shown, and not when its code did not load.
  router.on("success", ({ detail: { page, visitId } }) => {
    shown(page, visitId);
  });
  router.on("error", ({ detail: { page, visitId } }) => {
    if (page) {
      shown(page, visitId);
    }
  });
}
