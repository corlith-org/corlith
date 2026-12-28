/**
 * The wording of the page that comes, against the client library itself: a visit from a page with
 * part of the wording to one that needs the whole, Back, Forward, and what happens when it does not
 * arrive.
 */
import type { HttpClient, HttpRequestConfig, HttpResponse, Page } from "@inertiajs/core";
import { createInertiaApp, router } from "@inertiajs/react";
import { act } from "@testing-library/react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { appTree } from "../app";
import { useT } from "../hooks/useMessages";
import { Messages } from "./messages";
import { wholeWording } from "./wording";

const PART = "/interface/en/admin.aaaaaaaaaaaaaaaa.json";
const WHOLE = "/interface/en/admin.bbbbbbbbbbbbbbbb.json";
const VERSION = "assets~bbbbbbbbbbbbbbbb";
const part = { lang: "en", rtl: false, m: { plain: "Dashboard" } };
const whole = { lang: "en", rtl: false, m: { plain: "Dashboard", special: "Sign-in security" } };

/** The page at `url`; one below `/special` needs the whole. */
function pageAt(url: string, version = VERSION): Page {
  return { component: "Page", props: { errors: {} }, url, version, ...(url.startsWith("/special") ? { wholeWording: true } : {}) } as unknown as Page;
}

const asked: string[] = [];
const http: HttpClient = {
  request(config: HttpRequestConfig): Promise<HttpResponse> {
    const { pathname } = new URL(config.url, window.location.href);
    asked.push(pathname);
    return Promise.resolve({ status: 200, headers: { "x-inertia": "true" }, data: JSON.stringify(pageAt(pathname)) });
  },
};

const fetched = vi.fn<(href: string) => Promise<Response>>();
const load = vi.fn<(url: string) => void>();
const messages = new Messages(part);
let worded = wholeWording(messages, PART, load, 300);

/** All that was ever drawn. */
const drawn: string[] = [];
function Screen() {
  const t = useT();
  const text = window.location.pathname.startsWith("/special") ? t("special") : t("plain");
  drawn.push(text);
  return <output>{text}</output>;
}
const Failed = () => <output>This page did not load completely</output>;
const shown = () => document.querySelector("output")?.textContent;
const moment = () => new Promise((done) => setTimeout(done, 50));

async function go(url: string): Promise<void> {
  await act(async () => {
    router.visit(url);
    await moment();
  });
}

async function through(step: "back" | "forward"): Promise<void> {
  await act(async () => {
    window.history[step]();
    await moment();
  });
}

beforeAll(async () => {
  vi.spyOn(window, "scrollTo").mockImplementation(() => undefined);
  window.history.replaceState(null, "", "/plain");
  const el = document.createElement("div");
  el.id = "app";
  document.body.append(el);
  await act(async () => {
    await createInertiaApp({
      page: pageAt("/plain") as never,
      resolve: async (_name, page) => {
        return ((await worded(page)) ? Screen : Failed) as never;
      },
      http,
      progress: false,
      setup({ el: target, App, props }) {
        createRoot(target).render(appTree(App as never, props, messages));
      },
    });
  });
});

beforeEach(async () => {
  vi.stubGlobal("fetch", fetched);
  fetched.mockReset().mockImplementation(() => Promise.resolve(new Response(JSON.stringify(whole))));
  load.mockReset();
  await go("/plain");
  // As a document that was loaded with the part.
  messages.data = part;
  worded = wholeWording(messages, PART, load, 300);
  asked.length = 0;
  drawn.length = 0;
});

afterEach(() => {
  vi.unstubAllGlobals();
});

it("fetches the rest before the page is drawn, once, and has it on Back, Forward and elsewhere", async () => {
  await go("/special");
  expect(shown()).toBe("Sign-in security");
  expect(fetched).toHaveBeenCalledExactlyOnceWith(WHOLE, { credentials: "same-origin" });
  await through("back");
  expect([window.location.pathname, shown()]).toEqual(["/plain", "Dashboard"]);
  await through("forward");
  expect([window.location.pathname, shown()]).toEqual(["/special", "Sign-in security"]);
  // Out of the history: the server was asked for neither.
  expect(asked).toEqual(["/special"]);
  await go("/special/more");
  expect(shown()).toBe("Sign-in security");
  expect(fetched).toHaveBeenCalledTimes(1);
  expect(load).not.toHaveBeenCalled();
  expect(drawn).not.toContain("special");
});

it("fetches it for a page that Forward brings to a document loaded with the part", async () => {
  await go("/special");
  await through("back");
  messages.data = part;
  worded = wholeWording(messages, PART, load, 300);
  fetched.mockClear();
  drawn.length = 0;
  await through("forward");
  expect(shown()).toBe("Sign-in security");
  expect(fetched).toHaveBeenCalledTimes(1);
  expect(drawn).not.toContain("special");
});

it("asks once more for what did not arrive", async () => {
  fetched.mockRejectedValueOnce(new TypeError("Failed to fetch"));
  await go("/special");
  await vi.waitFor(() => {
    expect(shown()).toBe("Sign-in security");
  });
  expect(fetched).toHaveBeenCalledTimes(2);
  expect(load).not.toHaveBeenCalled();
});

it.each([
  ["no answer", () => Promise.reject(new TypeError("Failed to fetch"))],
  ["an error", () => Promise.resolve(new Response("{}", { status: 503 }))],
  ["no catalogue", () => Promise.resolve(new Response('{"m":[]}'))],
])("loads the document and never draws the page when it gets %s", async (_what, answer) => {
  const logged = vi.spyOn(console, "error").mockImplementation(() => undefined);
  fetched.mockImplementation(answer);
  await go("/special");
  await vi.waitFor(() => {
    expect(load).toHaveBeenCalledExactlyOnceWith("/special");
  });
  await act(moment);
  expect(shown()).toBe("Dashboard");
  // The document did not load either, as when somebody would not leave what they typed.
  await act(async () => {
    await vi.waitFor(() => {
      expect(shown()).toBe("This page did not load completely");
    });
  });
  expect(drawn).not.toContain("special");
  expect(logged).toHaveBeenCalled();
  logged.mockRestore();
});

it("does not lead to a page that Back has overtaken", async () => {
  await go("/special");
  await through("back");
  messages.data = part;
  worded = wholeWording(messages, PART, load, 300);
  fetched.mockReset().mockRejectedValue(new TypeError("Failed to fetch"));
  await through("forward");
  await through("back");
  await act(() => new Promise((done) => setTimeout(done, 600)));
  expect(fetched).toHaveBeenCalledTimes(2);
  expect(load).not.toHaveBeenCalled();
  expect([window.location.pathname, shown()]).toEqual(["/plain", "Dashboard"]);
});

it("builds the address of a hash alone", async () => {
  const logged = vi.spyOn(console, "error").mockImplementation(() => undefined);
  for (const version of ["assets", "assets~", "assets~../../evil", "assets~BBBBBBBBBBBBBBBB", "assets~bbbbbbbbbbbbbbbb0", "assets~bbbbbbbbbbbbbbbb/../x"]) {
    void worded(pageAt("/special", version));
    await vi.waitFor(() => {
      expect(load, version).toHaveBeenCalledTimes(1);
    });
    load.mockClear();
  }
  expect(fetched).not.toHaveBeenCalled();
  logged.mockRestore();
});

it("asks for nothing where the document has the whole, or no catalogue at all", async () => {
  await wholeWording(messages, WHOLE, load)(pageAt("/special"));
  await wholeWording(messages, null, load)(pageAt("/special"));
  expect(fetched).not.toHaveBeenCalled();
  expect(load).not.toHaveBeenCalled();
});
