import type { Page } from "@inertiajs/core";
import { router } from "@inertiajs/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { spyVisits, visit } from "../test/harness";
import { anotherTabSignsOut, FakeChannel, markFromAnotherTab, messageFromAnotherTab, useFakeChannel } from "../test/tabs";
import type * as HistoryKey from "./history-key";

const MARK = "corlith.history";
/** Where the client library keeps the key (`@inertiajs/core`, `encryption.ts`). */
const KEY = "historyKey";

const listening: [EventTarget, string, EventListenerOrEventListenerObject][] = [];

/** A document of this tab starts: a fresh module, watching. */
async function start(): Promise<typeof HistoryKey> {
  vi.resetModules();
  const module = await import("./history-key");
  module.watchHistoryKey();
  return module;
}

function holdKey(): void {
  window.sessionStorage.setItem(KEY, "[1]");
}

const holdsKey = () => window.sessionStorage.getItem(KEY) !== null;

/** The visit that began last and has not ended, as the client library has them. */
let running: string | null = null;

function fire(name: "start" | "finish", id: string, only: string[] = []): void {
  running = name === "start" ? id : null;
  document.dispatchEvent(new CustomEvent(`inertia:${name}`, { detail: { visit: { id, only, except: [] } } }));
}

/** The props of the one page there is: the library shows the very ones that arrived. */
const PROPS = {};
const page = (clearHistory = false, encryptHistory = false) =>
  ({ component: "Admin/Dashboard", props: PROPS, url: "/admin", clearHistory, encryptHistory }) as unknown as Page;

/** The answer to a visit is about to be shown: the page's code is still to be loaded. */
function answered(clearHistory = false): void {
  document.dispatchEvent(new CustomEvent("inertia:beforeUpdate", { detail: { page: page(clearHistory) } }));
}

/** That page is on the screen and in the history: `error` instead of `success` when it reports form errors. */
function committed(visitId: string, name: "success" | "error" = "success", shown = page()): void {
  document.dispatchEvent(new CustomEvent(`inertia:${name}`, { detail: { page: shown, visitId, errors: {} } }));
}

/** The running visit's page arrives and is shown; without a running visit, that of one of its own. */
function arrives(clearHistory = false): void {
  const id = running;
  if (id === null) {
    fire("start", "own");
  }
  answered(clearHistory);
  committed(id ?? "own");
  if (id === null) {
    fire("finish", "own");
  }
}

beforeEach(() => {
  window.localStorage.clear();
  window.sessionStorage.clear();
  useFakeChannel();
  running = null;
  document.documentElement.removeAttribute("data-held");
  for (const target of [window, document]) {
    const add = target.addEventListener.bind(target);
    vi.spyOn(target, "addEventListener").mockImplementation((type: string, listener: EventListenerOrEventListenerObject) => {
      listening.push([target, type, listener]);
      add(type, listener);
    });
  }
});

afterEach(() => {
  for (const [target, type, listener] of listening.splice(0)) {
    target.removeEventListener(type, listener);
  }
  vi.unstubAllGlobals();
});

describe("a tab that is told", () => {
  it("forgets its key at once, and neither answers nor asks the server", async () => {
    const visits = spyVisits();
    await start();
    holdKey();
    messageFromAnotherTab();
    expect(holdsKey()).toBe(false);
    expect(FakeChannel.sent).toEqual([]);
    expect(window.localStorage.getItem(MARK)).toBeNull();
    expect(visits).not.toHaveBeenCalled();
  });

  it.each([[{ url: "https://evil.example/" }], [null], ["keep"]])("does the same whatever the message holds: %j", async (data) => {
    const visits = spyVisits();
    await start();
    holdKey();
    messageFromAnotherTab(data);
    expect(holdsKey()).toBe(false);
    expect(visits).not.toHaveBeenCalled();
  });

  it("forgets the key made for the page still on the screen, until the server's next page", async () => {
    await start();
    messageFromAnotherTab();
    // The library saves the page on the screen again: its remembered state changed.
    holdKey();
    window.dispatchEvent(new PopStateEvent("popstate"));
    expect(holdsKey()).toBe(false);
    holdKey();
    arrives();
    expect(holdsKey()).toBe(false);
    // From here on the key is that of the new pages.
    holdKey();
    window.dispatchEvent(new PopStateEvent("popstate"));
    arrives();
    expect(holdsKey()).toBe(true);
  });

  it("does not take an answer that was under way for a page made afterwards", async () => {
    await start();
    fire("start", "early");
    anotherTabSignsOut();
    arrives();
    holdKey();
    fire("finish", "early");
    window.dispatchEvent(new PopStateEvent("popstate"));
    expect(holdsKey()).toBe(false);
    fire("start", "next");
    arrives();
    holdKey();
    fire("finish", "next");
    window.dispatchEvent(new PopStateEvent("popstate"));
    expect(holdsKey()).toBe(true);
  });

  it("does not take a part of the page on the screen for a page made afterwards", async () => {
    await start();
    anotherTabSignsOut();
    fire("start", "part", ["entity"]);
    arrives();
    holdKey();
    fire("finish", "part");
    window.dispatchEvent(new PopStateEvent("popstate"));
    expect(holdsKey()).toBe(false);
  });
});

describe("a tab that was told while the next page loads (fifty-sixth review AW1)", () => {
  const back = () => window.dispatchEvent(new PopStateEvent("popstate"));

  it("stays stale until that page is shown, and the key of what was saved meanwhile does not stay", async () => {
    await start();
    anotherTabSignsOut();
    fire("start", "next");
    answered();
    // The page's code is loading, and the library saves the page still on the screen.
    holdKey();
    back();
    expect(holdsKey()).toBe(false);
    holdKey();
    committed("next");
    expect(holdsKey()).toBe(false);
    fire("finish", "next");
    holdKey();
    back();
    expect(holdsKey()).toBe(true);
  });

  it("stays stale when a visit reports the page that is there already, whose answer the library dropped (AY3)", async () => {
    await start();
    // The page on the screen came with this visit.
    arrives();
    anotherTabSignsOut();
    fire("start", "dropped");
    committed("dropped");
    fire("finish", "dropped");
    holdKey();
    back();
    expect(holdsKey()).toBe(false);
  });

  it("stays stale when that page is never shown, until one is", async () => {
    await start();
    anotherTabSignsOut();
    fire("start", "failed");
    answered();
    fire("finish", "failed");
    holdKey();
    back();
    expect(holdsKey()).toBe(false);
    fire("start", "next");
    answered();
    committed("next", "error");
    fire("finish", "next");
    holdKey();
    back();
    expect(holdsKey()).toBe(true);
  });

  it("is not taken for up to date by a visit that Back ended while its page was being shown", async () => {
    await start();
    anotherTabSignsOut();
    fire("start", "left");
    answered();
    fire("finish", "left");
    committed("left");
    holdKey();
    back();
    expect(holdsKey()).toBe(false);
  });

  it("stays stale while an answer from before it was told may still come", async () => {
    await start();
    fire("start", "early");
    anotherTabSignsOut();
    fire("start", "next");
    answered();
    committed("next");
    fire("finish", "next");
    holdKey();
    back();
    expect(holdsKey()).toBe(false);
  });

  it("is told again by a mark left while the page was on its way", async () => {
    await start();
    anotherTabSignsOut();
    fire("start", "next");
    markFromAnotherTab();
    answered();
    committed("next");
    fire("finish", "next");
    holdKey();
    back();
    expect(holdsKey()).toBe(false);
  });

  it("is the same for the tab the server orders to clear its history", async () => {
    await start();
    fire("start", "sign-in");
    answered(true);
    holdKey();
    committed("sign-in");
    fire("finish", "sign-in");
    expect(holdsKey()).toBe(false);
    expect(window.sessionStorage.getItem(MARK)).toBe(window.localStorage.getItem(MARK));
  });

  it("has the new page saved once more if it is kept encrypted, and only then", async () => {
    const saved = vi.spyOn(router, "remember").mockImplementation(() => undefined);
    await start();
    const next = (encryptHistory: boolean) => {
      fire("start", "next");
      answered();
      committed("next", "success", page(false, encryptHistory));
      fire("finish", "next");
    };
    next(true);
    expect(saved).not.toHaveBeenCalled();
    anotherTabSignsOut();
    next(false);
    expect(saved).not.toHaveBeenCalled();
    anotherTabSignsOut();
    next(true);
    next(true);
    expect(saved).toHaveBeenCalledTimes(1);
  });

  it("is still stale in the document it goes to, and up to date there", async () => {
    await start();
    anotherTabSignsOut();
    holdKey();
    await start();
    expect(holdsKey()).toBe(false);
    expect(window.sessionStorage.getItem(MARK)).toBe(window.localStorage.getItem(MARK));
  });

  it("is still stale once the page of a document that was loading is shown", async () => {
    const { pageArrives } = await start();
    messageFromAnotherTab();
    pageArrives(page(true));
    holdKey();
    back();
    expect(holdsKey()).toBe(false);
  });
});

describe("a tab that did not hear the message", () => {
  it("counts a page it asks for after the mark was left as a new one (AW4)", async () => {
    await start();
    markFromAnotherTab();
    fire("start", "next");
    answered();
    committed("next");
    fire("finish", "next");
    holdKey();
    window.dispatchEvent(new PopStateEvent("popstate"));
    expect(holdsKey()).toBe(true);
  });

  it("notices between its start and its first page", async () => {
    const { pageArrives } = await start();
    holdKey();
    markFromAnotherTab();
    pageArrives(page());
    expect(holdsKey()).toBe(false);
  });

  it("notices when it comes out of the back/forward cache after another document of the tab did", async () => {
    await start();
    // Another document of this tab acted on the mark, and holds a key of its own.
    window.sessionStorage.setItem(MARK, markFromAnotherTab());
    holdKey();
    window.dispatchEvent(new Event("pageshow"));
    expect(holdsKey()).toBe(false);
  });

  it.each<[string, () => void]>([
    ["is shown again", () => document.dispatchEvent(new Event("visibilitychange"))],
    ["comes out of the back/forward cache", () => window.dispatchEvent(new Event("pageshow"))],
    ["goes back before it was told", () => window.dispatchEvent(new PopStateEvent("popstate"))],
  ])("notices when it %s", async (_, wake) => {
    await start();
    holdKey();
    wake();
    expect(holdsKey()).toBe(true);
    markFromAnotherTab();
    wake();
    expect(holdsKey()).toBe(false);
  });

  it("notices when it is loaded again after it was discarded, once", async () => {
    await start();
    holdKey();
    markFromAnotherTab();
    await start();
    expect(holdsKey()).toBe(false);
    holdKey();
    await start();
    expect(holdsKey()).toBe(true);
  });

  it("notices when it was copied, key and mark, from one that had not noticed", async () => {
    window.sessionStorage.setItem(MARK, markFromAnotherTab());
    holdKey();
    await start();
    // A copy of a tab that is up to date keeps its history.
    expect(holdsKey()).toBe(true);
    markFromAnotherTab();
    holdKey();
    await start();
    expect(holdsKey()).toBe(false);
  });

  it("has no channel open while it is in the back/forward cache, and one again afterwards", async () => {
    await start();
    window.dispatchEvent(new Event("pagehide"));
    expect(FakeChannel.open.size).toBe(0);
    window.dispatchEvent(new Event("pageshow"));
    expect(FakeChannel.open.size).toBe(1);
    holdKey();
    messageFromAnotherTab();
    expect(holdsKey()).toBe(false);
  });
});

describe("the mark", () => {
  const marks = () => [window.localStorage.getItem(MARK), window.sessionStorage.getItem(MARK)];

  it("is not written, in either storage, for a visitor of a browser where nobody signed in (AW2)", async () => {
    const written = vi.spyOn(Storage.prototype, "setItem");
    const { pageArrives } = await start();
    pageArrives(page());
    arrives();
    window.dispatchEvent(new PopStateEvent("popstate"));
    messageFromAnotherTab();
    arrives();
    window.dispatchEvent(new Event("pageshow"));
    expect(written).not.toHaveBeenCalled();
    expect([window.localStorage.length, window.sessionStorage.length]).toEqual([0, 0]);
  });

  it("goes from the tab's own storage once it is gone from the one that is shared", async () => {
    const { forgetHistoryEverywhere } = await start();
    forgetHistoryEverywhere();
    arrives();
    expect(marks()[1]).toBe(marks()[0]);
    window.localStorage.clear();
    arrives();
    expect(marks()).toEqual([null, null]);
  });

  it.each([
    [0, "1", "2"],
    [0.9999, "100", "200"],
  ])("is a count that is never empty and never the one before (random: %d) (AW3)", async (random, first, second) => {
    vi.spyOn(Math, "random").mockReturnValue(random);
    const { forgetHistoryEverywhere } = await start();
    forgetHistoryEverywhere();
    expect(marks()[0]).toBe(first);
    forgetHistoryEverywhere();
    expect(marks()[0]).toBe(second);
  });

  it("goes on from the shared one when this tab had not noticed it", async () => {
    vi.spyOn(Math, "random").mockReturnValue(0);
    window.localStorage.setItem(MARK, "5");
    await start();
    window.localStorage.setItem(MARK, "50");
    answered(true);
    expect(marks()[0]).toBe("51");
  });

  it("goes on from the tab's own when the shared one was cleared", async () => {
    vi.spyOn(Math, "random").mockReturnValue(0);
    window.localStorage.setItem(MARK, "41");
    const { forgetHistoryEverywhere } = await start();
    window.localStorage.clear();
    // Heard before it can notice: what it acted on is all there is to go on from.
    document.dispatchEvent(new CustomEvent("inertia:beforeUpdate", { detail: { page: page(true) } }));
    expect(marks()[0]).toBe("42");
    forgetHistoryEverywhere();
    expect(marks()[0]).toBe("43");
  });

  it.each(["k3j9x2", "-5", "1e400", String(Number.MAX_SAFE_INTEGER)])("replaces %s, whatever wrote it", async (value) => {
    vi.spyOn(Math, "random").mockReturnValue(0);
    window.localStorage.setItem(MARK, value);
    const { forgetHistoryEverywhere } = await start();
    forgetHistoryEverywhere();
    expect(marks()[0]).toMatch(/^[1-9]\d*$/);
    expect(marks()[0]).not.toBe(value);
  });
});

/** The browser's own channel (Node's here), with another one of the same name for the other tab. */
describe("over a real BroadcastChannel (AW6)", () => {
  let other: BroadcastChannel;
  const heard: unknown[] = [];

  beforeEach(() => {
    vi.unstubAllGlobals();
    heard.length = 0;
    other = new BroadcastChannel(MARK);
    other.onmessage = (event) => heard.push(event.data);
  });

  afterEach(() => {
    other.close();
    window.dispatchEvent(new Event("pagehide"));
  });

  it("a tab hears another's sign-out, and says nothing", async () => {
    expect(BroadcastChannel).not.toBe(FakeChannel);
    await start();
    holdKey();
    other.postMessage("forget");
    await vi.waitFor(() => {
      expect(holdsKey()).toBe(false);
    });
    expect(heard).toEqual([]);
    expect(marks()).toBeNull();
  });

  it("a sign-out reaches another tab, and does not come back to the one that signed out", async () => {
    const { forgetHistoryEverywhere } = await start();
    forgetHistoryEverywhere();
    arrives();
    holdKey();
    await vi.waitFor(() => {
      expect(heard).toEqual(["forget"]);
    });
    expect(holdsKey()).toBe(true);
  });

  const marks = () => window.localStorage.getItem(MARK);
});

describe("telling the other tabs", () => {
  it("says nothing but that, and leaves a new mark each time", async () => {
    const { forgetHistoryEverywhere } = await start();
    holdKey();
    forgetHistoryEverywhere();
    expect(holdsKey()).toBe(false);
    const first = window.localStorage.getItem(MARK);
    forgetHistoryEverywhere();
    expect(first).toMatch(/^[a-z0-9]+$/);
    expect(window.localStorage.getItem(MARK)).not.toBe(first);
    expect(FakeChannel.sent).toEqual(["forget", "forget"]);
  });

  it("happens at the click on a sign-out and when it ends", async () => {
    await start();
    // The module the running document uses.
    const { logout } = await import("./session");
    const visits = spyVisits();
    logout();
    expect(FakeChannel.sent).toHaveLength(1);
    visit(visits).options.onFinish?.({} as never);
    expect(FakeChannel.sent).toHaveLength(2);
  });

  it("happens when the server orders this tab to clear its history: a sign-in, a session found ended", async () => {
    await start();
    arrives();
    expect(FakeChannel.sent).toEqual([]);
    fire("start", "sign-in");
    arrives(true);
    fire("finish", "sign-in");
    expect(FakeChannel.sent).toEqual(["forget"]);
    // This tab's own next key is that of the new account's pages, and it stays.
    holdKey();
    window.dispatchEvent(new Event("pageshow"));
    arrives();
    expect(holdsKey()).toBe(true);
    expect(FakeChannel.sent).toHaveLength(1);
  });

  it("happens when a page loaded with its document carries the order, which this tab obeys too", async () => {
    const { pageArrives } = await start();
    pageArrives(undefined);
    pageArrives(page());
    holdKey();
    expect(FakeChannel.sent).toEqual([]);
    pageArrives(page(true));
    expect(FakeChannel.sent).toEqual(["forget"]);
    expect(holdsKey()).toBe(false);
    // That page is the first of its document: its key stays.
    holdKey();
    window.dispatchEvent(new PopStateEvent("popstate"));
    expect(holdsKey()).toBe(true);
  });

  it("does not happen for a page out of the history that once carried the order", async () => {
    await start();
    document.dispatchEvent(new CustomEvent("inertia:navigate", { detail: { page: page(true), type: "history" } }));
    expect(FakeChannel.sent).toEqual([]);
  });
});

describe("a page the browser kept whole (fifty-eighth review AY1)", () => {
  const held = () => document.documentElement.hasAttribute("data-held");
  const signedIn = (id = "1"): Page => ({ ...page(false, true), props: { errors: {}, auth: { user: { id } } } });
  const freeze = () => window.dispatchEvent(new Event("pagehide"));
  const thaw = () => {
    const event = Object.assign(new Event("pageshow"), { persisted: true });
    window.dispatchEvent(event);
  };

  /** A document whose page is `arrived`, on the screen. */
  async function showing(arrived: Page): Promise<typeof HistoryKey> {
    const module = await start();
    module.pageArrives(arrived);
    return module;
  }

  it("is hidden when it is left, and there again at once while nobody signed out", async () => {
    const visits = spyVisits();
    await showing(signedIn());
    expect(held()).toBe(false);
    freeze();
    expect(held()).toBe(true);
    thaw();
    expect(held()).toBe(false);
    expect(visits).not.toHaveBeenCalled();
  });

  it("is hidden for an account also where nothing is encrypted, and never for a visitor", async () => {
    await showing({ ...signedIn(), encryptHistory: false });
    freeze();
    expect(held()).toBe(true);
    thaw();
    fire("start", "sign-out");
    const visitors = page();
    document.dispatchEvent(new CustomEvent("inertia:beforeUpdate", { detail: { page: visitors } }));
    committed("sign-out", "success", visitors);
    fire("finish", "sign-out");
    freeze();
    expect(held()).toBe(false);
    const visits = spyVisits();
    markFromAnotherTab();
    thaw();
    expect(visits).not.toHaveBeenCalled();
  });

  it("stays hidden after a sign-out until the server's page is there, and is asked for once", async () => {
    const visits = spyVisits();
    await showing(signedIn());
    const library = vi.fn();
    window.addEventListener("pageshow", library);
    freeze();
    markFromAnotherTab();
    thaw();
    expect(held()).toBe(true);
    expect(library).not.toHaveBeenCalled();
    expect(visits).toHaveBeenCalledTimes(1);
    expect(visit(visits).options).toMatchObject({ preserveState: true, preserveScroll: true, replace: true });
    // A part of the old page is no answer, nor is one that was not put on the screen.
    fire("start", "part", ["entity"]);
    arrives();
    fire("finish", "part");
    expect(held()).toBe(true);
    fire("start", "asked");
    answered();
    committed("asked", "success", signedIn());
    expect(held()).toBe(true);
    answered();
    committed("asked");
    expect(held()).toBe(false);
    window.removeEventListener("pageshow", library);
  });

  it("is asked for when it was told before it was left, or when no marks can be compared", async () => {
    const visits = spyVisits();
    await showing(signedIn());
    messageFromAnotherTab();
    freeze();
    thaw();
    expect(held()).toBe(true);
    expect(visits).toHaveBeenCalledTimes(1);
    fire("start", "asked");
    document.dispatchEvent(new CustomEvent("inertia:beforeUpdate", { detail: { page: page(false, true) } }));
    committed("asked", "success", page(false, true));
    fire("finish", "asked");
    expect(held()).toBe(false);
    freeze();
    vi.spyOn(window, "localStorage", "get").mockImplementation(() => {
      throw new DOMException("The operation is insecure.", "SecurityError");
    });
    thaw();
    expect(held()).toBe(true);
    expect(visits).toHaveBeenCalledTimes(2);
  });

  it("gives way to a visitor's page out of the history, and another private one is asked for", async () => {
    const visits = spyVisits();
    await showing(signedIn());
    freeze();
    markFromAnotherTab();
    thaw();
    const goesBackTo = (to: Page) =>
      document.dispatchEvent(new CustomEvent("inertia:navigate", { detail: { page: to, type: "history" } }));
    goesBackTo({ ...signedIn(), encryptHistory: false });
    expect(held()).toBe(true);
    expect(visits).toHaveBeenCalledTimes(2);
    goesBackTo(page());
    expect(held()).toBe(false);
  });

  describe("loaded by Back or Forward", () => {
    const reload = vi.fn();
    const draw = vi.fn();

    beforeEach(() => {
      reload.mockReset();
      draw.mockReset();
      vi.stubGlobal("location", { href: "http://localhost/admin", reload });
      loadedBy("back_forward");
    });

    afterEach(() => {
      window.history.replaceState(null, "");
    });

    function loadedBy(type: string): void {
      vi.spyOn(performance, "getEntriesByType").mockReturnValue([{ type } as unknown as PerformanceEntry]);
    }

    /** The entry of the history says that it holds `kept`; `null` for one the tab's key does not open. */
    function entry(kept: Page | null): void {
      window.history.replaceState({ page: new ArrayBuffer(8) }, "");
      vi.spyOn(router, "decryptHistory").mockImplementation(() =>
        kept === null ? Promise.reject(new Error("Unable to decrypt history")) : Promise.resolve(kept),
      );
    }

    it("is drawn when the tab's key opens its entry", async () => {
      const { drawArrived } = await showing(signedIn());
      entry(signedIn());
      await drawArrived(signedIn(), draw);
      expect(draw).toHaveBeenCalledTimes(1);
      expect(reload).not.toHaveBeenCalled();
      expect(held()).toBe(false);
    });

    it.each<[string, () => void]>([
      ["the tab's key does not open its entry", () => {
        entry(null);
      }],
      ["the entry is another account's", () => {
        entry(signedIn("2"));
      }],
      ["the entry is not encrypted", () => {
        window.history.replaceState({ page: { ...signedIn(), encryptHistory: false } }, "");
      }],
      ["there is nothing in the entry", () => undefined],
      ["somebody signs out while it is found out", () => {
        entry(signedIn());
        markFromAnotherTab();
      }],
    ])("is not drawn, and loaded from the server, when %s", async (_, prepare) => {
      const { drawArrived } = await showing(signedIn());
      prepare();
      await drawArrived(signedIn(), draw);
      expect(draw).not.toHaveBeenCalled();
      expect(reload).toHaveBeenCalledTimes(1);
      expect(held()).toBe(true);
      // Left while it was being loaded, and shown again as it was: empty.
      freeze();
      thaw();
      expect(reload).toHaveBeenCalledTimes(2);
    });

    it("is drawn at once if it is a visitor's, or was not loaded so", async () => {
      const { drawArrived } = await showing(page());
      void drawArrived(page(), draw);
      expect(draw).toHaveBeenCalledTimes(1);
      void drawArrived(undefined, draw);
      expect(draw).toHaveBeenCalledTimes(2);
      loadedBy("navigate");
      void drawArrived(signedIn(), draw);
      expect(draw).toHaveBeenCalledTimes(3);
      expect(reload).not.toHaveBeenCalled();
    });
  });
});

describe("where the browser refuses", () => {
  function refuse(name: "localStorage" | "sessionStorage"): void {
    vi.spyOn(window, name, "get").mockImplementation(() => {
      throw new DOMException("The operation is insecure.", "SecurityError");
    });
  }

  it("storage, a sign-out still tells the tabs that run, and drops the pages fetched ahead", async () => {
    refuse("localStorage");
    refuse("sessionStorage");
    const flushed = vi.spyOn(router, "flushAll");
    const { forgetHistoryEverywhere } = await start();
    forgetHistoryEverywhere();
    expect(FakeChannel.sent).toEqual(["forget"]);
    expect(flushed).toHaveBeenCalled();
    messageFromAnotherTab();
    window.dispatchEvent(new Event("pageshow"));
    arrives();
  });

  it("storage that all tabs share, a message still counts until the server's next page", async () => {
    refuse("localStorage");
    await start();
    messageFromAnotherTab();
    holdKey();
    window.dispatchEvent(new PopStateEvent("popstate"));
    expect(holdsKey()).toBe(false);
  });

  it("to store the mark, a tab that signed out is not told by it for ever", async () => {
    refuse("localStorage");
    const { forgetHistoryEverywhere } = await start();
    forgetHistoryEverywhere();
    arrives(true);
    holdKey();
    window.dispatchEvent(new PopStateEvent("popstate"));
    expect(holdsKey()).toBe(true);
  });

  it.each<[string, unknown]>([
    ["has no channels", undefined],
    [
      "throws for one",
      function refused() {
        throw new DOMException("The operation is insecure.", "SecurityError");
      },
    ],
  ])("a channel (%s), the mark alone tells the tabs", async (_, channel) => {
    vi.stubGlobal("BroadcastChannel", channel);
    const { forgetHistoryEverywhere } = await start();
    forgetHistoryEverywhere();
    expect(window.localStorage.getItem(MARK)).not.toBeNull();
    arrives();
    holdKey();
    markFromAnotherTab();
    document.dispatchEvent(new Event("visibilitychange"));
    window.dispatchEvent(new Event("pagehide"));
    expect(holdsKey()).toBe(false);
  });

  it("a message on a channel that closed meanwhile, nothing fails", async () => {
    const { forgetHistoryEverywhere } = await start();
    FakeChannel.open.clear();
    expect(forgetHistoryEverywhere).not.toThrow();
    expect(window.localStorage.getItem(MARK)).not.toBeNull();
  });
});
