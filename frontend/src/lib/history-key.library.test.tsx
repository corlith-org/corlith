/**
 * The key against the client library itself: what it does with the page on the screen, scroll
 * positions, remembered state and the history once another tab's sign-out took the key away.
 */
import type { HttpClient, HttpRequestConfig, HttpResponse } from "@inertiajs/core";
import { createInertiaApp, router } from "@inertiajs/react";
import { act } from "@testing-library/react";
import { createRoot } from "react-dom/client";
import { afterAll, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { handleNetworkError } from "../app";
import { anotherTabSignsOut, FakeChannel, markFromAnotherTab, useFakeChannel } from "../test/tabs";
import { pageArrives, watchHistoryKey } from "./history-key";

const KEY = "historyKey";
/** What the server was asked for, in order. */
const asked: string[] = [];
const failures: unknown[] = [];
const onFailure = (reason: unknown) => failures.push(reason);
let made = 0;
/** Loads the next page's code. */
let load: () => Promise<unknown> = () => Promise.resolve(Screen);

/** The server's page at `url`: each one it makes is told apart by its number. */
function serverPage(url: string) {
  made += 1;
  return { component: "Page", props: { errors: {}, made }, url, version: "1", encryptHistory: true, flash: {}, rescuedProps: [] };
}

const http: HttpClient = {
  request(config: HttpRequestConfig): Promise<HttpResponse> {
    const { pathname } = new URL(config.url, window.location.href);
    asked.push(pathname);
    return Promise.resolve({ status: 200, headers: { "x-inertia": "true" }, data: JSON.stringify(serverPage(pathname)) });
  },
};

const shown = () => document.querySelector("output")?.textContent;
const key = () => window.sessionStorage.getItem(KEY);
const statePage = () => (window.history.state as { page: unknown } | null)?.page;

function Screen({ made: number }: { made: number }) {
  return (
    <>
      <output>{number}</output>
      <input aria-label="Title" />
    </>
  );
}

async function go(url: string, preserveState = false): Promise<void> {
  await act(async () => {
    await new Promise<void>((resolve) => {
      router.visit(url, {
        preserveState,
        onFinish: () => {
          resolve();
        },
      });
    });
  });
  expect(window.location.pathname).toBe(url);
  // After a sign-out the page is saved once more, under a key of its own.
  await vi.waitFor(() => {
    expect(key()).not.toBeNull();
  });
}

/** Start a visit whose page's code is held back, and wait until it is asked for. */
async function goAndHold(url: string): Promise<{ loads: () => Promise<void>; fails: () => Promise<void> }> {
  let loaded: (page: unknown) => void = () => undefined;
  let failed: (reason: Error) => void = () => undefined;
  const code = new Promise<unknown>((resolve, reject) => {
    loaded = resolve;
    failed = reject;
  });
  const wanted = vi.fn(() => code);
  load = wanted;
  const ended = new Promise<void>((resolve) => {
    router.visit(url, {
      onFinish: () => {
        resolve();
      },
    });
  });
  await vi.waitFor(() => {
    expect(wanted).toHaveBeenCalled();
  });
  load = () => Promise.resolve(Screen);
  const end = async (settle: () => void) => {
    await act(async () => {
      settle();
      await ended;
      await new Promise((resolve) => setTimeout(resolve, 50));
    });
  };
  return {
    loads: () =>
      end(() => {
        loaded(Screen);
      }),
    fails: () =>
      end(() => {
        failed(new TypeError("Failed to fetch dynamically imported module"));
      }),
  };
}

/** The skip link of every layout: the library saves the page on the screen again, at the new address. */
async function skipToContent(): Promise<void> {
  window.location.hash = "main";
  await vi.waitFor(() => {
    expect(statePage()).toBeInstanceOf(ArrayBuffer);
    expect(key()).not.toBeNull();
  });
}

async function back(to: string): Promise<void> {
  await act(async () => {
    window.history.back();
    await vi.waitFor(() => {
      expect(window.location.pathname).toBe(to);
    });
    // The page is decrypted, or asked for, and shown.
    await new Promise((resolve) => setTimeout(resolve, 50));
  });
}

beforeAll(async () => {
  process.on("unhandledRejection", onFailure);
  vi.spyOn(window, "scrollTo").mockImplementation(() => undefined);
  useFakeChannel();
  window.history.replaceState(null, "", "/start");
  const el = document.createElement("div");
  el.id = "app";
  document.body.append(el);
  router.on("networkError", handleNetworkError);
  watchHistoryKey();
  await act(async () => {
    await createInertiaApp({
      page: serverPage("/start") as never,
      resolve: () => load() as never,
      http,
      progress: false,
      setup({ el: target, App, props }) {
        pageArrives(props.initialPage);
        createRoot(target).render(<App {...props} />);
      },
    });
  });
  await vi.waitFor(() => {
    expect(statePage()).toBeInstanceOf(ArrayBuffer);
  });
});

afterAll(() => {
  process.off("unhandledRejection", onFailure);
});

beforeEach(async () => {
  await go("/admin/first");
  await go("/admin/second");
  asked.length = 0;
  failures.length = 0;
});

it("shows a page again without asking the server while nobody signs out", async () => {
  await back("/admin/first");
  expect(asked).toEqual([]);
  expect(key()).not.toBeNull();
});

it("asks the server for the page before, once another tab signed out", async () => {
  const before = Number(shown());
  anotherTabSignsOut();
  expect(key()).toBeNull();
  await back("/admin/first");
  expect(asked).toEqual(["/admin/first"]);
  expect(Number(shown())).toBeGreaterThan(before);
  expect(failures).toEqual([]);
});

it("asks the server when the message has not arrived by the time of Back", async () => {
  markFromAnotherTab();
  await back("/admin/first");
  expect(asked).toEqual(["/admin/first"]);
});

it("asks the server for the page when it comes out of the back/forward cache", async () => {
  markFromAnotherTab();
  await act(async () => {
    window.dispatchEvent(Object.assign(new Event("pageshow"), { persisted: true }));
    await new Promise((resolve) => setTimeout(resolve, 50));
  });
  expect(asked).toEqual(["/admin/second"]);
});

it("leaves the page on the screen working, typing included, with nothing asked and no error", async () => {
  const number = shown();
  const input = document.querySelector("input");
  if (input === null) {
    throw new Error("no input");
  }
  input.value = "typed, not saved";
  const old = key();
  anotherTabSignsOut();
  await act(async () => {
    // A scroll is saved beside the page, whose key is gone; a remembered form saves the page again.
    document.dispatchEvent(new Event("scroll"));
    await new Promise((resolve) => setTimeout(resolve, 200));
    router.remember({ title: "typed, not saved" }, "form");
    await vi.waitFor(() => {
      expect(key()).not.toBeNull();
    });
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
  expect(router.restore("form")).toEqual({ title: "typed, not saved" });
  expect(document.querySelector("input")).toBe(input);
  expect(input.value).toBe("typed, not saved");
  expect(shown()).toBe(number);
  expect(asked).toEqual([]);
  expect(FakeChannel.sent).toEqual([]);

  // The next page has a key of its own: neither the old one nor that of the page saved again.
  const interim = key();
  expect(interim).not.toBe(old);
  await go("/admin/third");
  expect(statePage()).toBeInstanceOf(ArrayBuffer);
  expect(key()).not.toBeNull();
  expect(key()).not.toBe(interim);
  await back("/admin/second");
  expect(asked).toEqual(["/admin/third", "/admin/second"]);
  // Pages shown since are kept as ever.
  await go("/admin/fourth");
  await back("/admin/second");
  expect(asked).toEqual(["/admin/third", "/admin/second", "/admin/fourth"]);
  expect(failures).toEqual([]);
});

it("asks the server for a page saved again while the next one's code loaded (AW1)", async () => {
  anotherTabSignsOut();
  const next = await goAndHold("/login");
  await skipToContent();
  const interim = key();
  await next.loads();
  expect(window.location.pathname).toBe("/login");
  // The new page is kept, under a key that stays and that the page before it was not saved under.
  expect(key()).not.toBeNull();
  expect(key()).not.toBe(interim);
  await expect(router.decryptHistory()).resolves.toMatchObject({ url: "/login" });
  asked.length = 0;
  await go("/elsewhere");
  await back("/login");
  expect(asked).toEqual(["/elsewhere"]);
  await back("/admin/second");
  expect(asked).toEqual(["/elsewhere", "/admin/second"]);
  expect(failures).toEqual([]);
});

it("keeps nothing of the page before when the next one's code does not load, and asks for it (AW1)", async () => {
  anotherTabSignsOut();
  const next = await goAndHold("/login");
  await next.fails();
  const kept = await router.decryptHistory();
  expect(kept.component).toBe("Error");
  expect(kept.props).not.toHaveProperty("made");
  await go("/elsewhere");
  asked.length = 0;
  await back("/admin/second");
  expect(asked).toEqual(["/admin/second"]);
  // The tab is no longer stale: what is shown since is kept.
  asked.length = 0;
  await go("/admin/third");
  await back("/admin/second");
  expect(asked).toEqual(["/admin/third"]);
  expect(failures).toEqual([]);
});

/** The Error page takes the screen: a request of the page there got no response. */
async function requestFails(): Promise<void> {
  await act(async () => {
    handleNetworkError(new CustomEvent("inertia:networkError", { cancelable: true }) as never);
    await new Promise((resolve) => setTimeout(resolve, 50));
  });
}

it("does not take a visit whose page lost the screen to the Error page for up to date (AY3)", async () => {
  anotherTabSignsOut();
  const next = await goAndHold("/admin/third");
  await requestFails();
  await expect(router.decryptHistory()).resolves.toMatchObject({ component: "Error" });
  // The library reports success, though its page was dropped.
  const reported = vi.fn();
  router.once("success", reported);
  await next.loads();
  expect(reported).toHaveBeenCalled();
  await go("/elsewhere");
  asked.length = 0;
  await back("/admin/second");
  expect(asked).toEqual(["/admin/second"]);
});

it("does not when the Error page's code does not load either, and the old page stays (AY3)", async () => {
  const number = shown();
  anotherTabSignsOut();
  const next = await goAndHold("/admin/third");
  load = () => Promise.reject(new TypeError("Failed to fetch dynamically imported module"));
  await requestFails();
  load = () => Promise.resolve(Screen);
  await next.loads();
  expect(shown()).toBe(number);
  await skipToContent();
  await go("/elsewhere");
  asked.length = 0;
  await back("/admin/second");
  expect(asked).toEqual(["/admin/second"]);
});

it("keeps a frozen page and what was typed in it, hidden until the server has answered (AY1)", async () => {
  const held = () => document.documentElement.hasAttribute("data-held");
  const input = document.querySelector("input");
  if (input === null) {
    throw new Error("no input");
  }
  input.value = "typed, not saved";
  const thaw = () => window.dispatchEvent(Object.assign(new Event("pageshow"), { persisted: true }));
  window.dispatchEvent(new Event("pagehide"));
  thaw();
  expect(held()).toBe(false);
  expect(asked).toEqual([]);
  window.dispatchEvent(new Event("pagehide"));
  markFromAnotherTab();
  await act(async () => {
    thaw();
    expect(held()).toBe(true);
    await vi.waitFor(() => {
      expect(held()).toBe(false);
    });
  });
  expect(asked).toEqual(["/admin/second"]);
  expect(document.querySelector("input")).toBe(input);
  expect(input.value).toBe("typed, not saved");
});

it("keeps a page shown again after each sign-out under a new key, its remembered state included", async () => {
  for (let turn = 0; turn < 3; turn += 1) {
    const old = key();
    anotherTabSignsOut();
    await go("/admin/second", true);
    expect(key()).not.toBe(old);
    await expect(router.decryptHistory()).resolves.toMatchObject({ url: "/admin/second" });
  }
});
