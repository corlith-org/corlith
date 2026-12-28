import type { GlobalEvent, Page } from "@inertiajs/core";
import { router } from "@inertiajs/react";
import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { Boundary, PageFailed } from "./components/PageFailed";

const createInertiaApp = vi.hoisted(() => vi.fn<(options: unknown) => Promise<void>>(() => Promise.resolve()));
vi.mock("@inertiajs/react", async (importOriginal) => {
  const actual = await importOriginal<Record<string, unknown>>();
  return { ...actual, createInertiaApp };
});

vi.mock("./lib/history-key", { spy: true });

const { boot, handleHttpException, handleNetworkError, NO_RESPONSE, pageTitle, resolveOrSay, resolvePage } = await import("./app");

const pageWith = (props: Record<string, unknown>): Page => ({ props } as unknown as Page);

const { HTTP_OPTIONS, SiteHttpClient } = await import("./lib/csrf");
const { hold, release } = await import("./lib/held-page");
const { fallbackMessages } = await import("./lib/messages");
const { drawArrived, pageArrives, watchHistoryKey } = await import("./lib/history-key");

describe("a page that does not arrive whole", () => {
  const Login = () => <p>Log in</p>;

  it("is asked for once more", async () => {
    const resolve = vi.fn().mockRejectedValueOnce(new TypeError("Failed to fetch")).mockResolvedValue(Login);
    await expect(resolveOrSay("Auth/Login", undefined, resolve)).resolves.toBe(Login);
    expect(resolve).toHaveBeenCalledTimes(2);
  });

  it("says so and offers to load it again", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const resolve = vi.fn().mockRejectedValue(new TypeError("Failed to fetch"));
    const Shown = await resolveOrSay("Auth/Login", undefined, resolve);
    render(<Shown />);
    expect(screen.getByRole("alert")).toHaveTextContent("This page did not load completely");
    expect(screen.getByRole("button", { name: "Load the page again" })).toBeInTheDocument();
    expect(logged).toHaveBeenCalled();
    logged.mockRestore();
  });

  it("says so when it cannot be drawn, and draws the next one", () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const Broken = (): never => {
      throw new Error("no such field");
    };
    const { rerender } = render(<Boundary of="/a" instead={<PageFailed />}><Broken /></Boundary>);
    expect(screen.getByRole("alert")).toHaveTextContent("could not be shown");
    rerender(<Boundary of="/b" instead={<PageFailed />}><Login /></Boundary>);
    expect(screen.getByText("Log in")).toBeInTheDocument();
    logged.mockRestore();
  });
});

describe("resolvePage", () => {
  it("loads pages by component name", async () => {
    const Login = () => null;
    const loaders = { "./pages/Auth/Login.tsx": () => Promise.resolve({ default: Login }) };
    await expect(resolvePage("Auth/Login", loaders)).resolves.toBe(Login);
  });

  it("rejects unknown names", async () => {
    await expect(resolvePage("Nope/Missing", {})).rejects.toThrow("Unknown page component: Nope/Missing");
  });

  it("finds every contract page in the real subtype", async () => {
    const names = [
      "Auth/Login",
      "Admin/Dashboard",
      "Admin/Content/Index",
      "Admin/Content/Form",
      "Admin/Content/Revisions",
      "Admin/Structure/Index",
      "Admin/Structure/Form",
      "Admin/People/Index",
      "Admin/People/Form",
      "Admin/People/Permissions",
      "Admin/Plugins/Index",
      "Admin/Plugins/Page",
      "Admin/Config/Index",
      "Admin/Assistant",
      "Admin/SiteAssistant",
      "Admin/Previews",
      "Admin/Media/Index",
      "Admin/Media/Show",
      "Site/Home",
      "Site/Entity",
      "Site/Term",
      "Admin/Content/Show",
      "Admin/Display/Index",
      "Admin/Display/Presentation",
      "Admin/Display/EntryForm",
      "Admin/Terms/Index",
      "Admin/Terms/Tree",
      "Error",
    ];
    for (const name of names) {
      await expect(resolvePage(name)).resolves.toBeTypeOf("function");
    }
    await expect(resolvePage("Auth/Login.test")).rejects.toThrow();
  });
});

describe("pageTitle", () => {
  it("appends the site name", () => {
    const page = pageWith({ site: { name: "Acme" } });
    expect(pageTitle("People", page)).toBe("People · Acme");
    expect(pageTitle("", page)).toBe("Acme");
    expect(pageTitle("Acme", page)).toBe("Acme");
  });

  it("does not repeat a site name the title pattern already put there", () => {
    const page = pageWith({ site: { name: "Acme" } });
    for (const title of ["People | Acme", "People · Acme", "People – Acme", "People - Acme", "People: Acme", "Acme | People", "Acme: People"]) {
      expect(pageTitle(title, page)).toBe(title);
    }
    // The name only mentioned is not the pattern's.
    expect(pageTitle("Working at Acme", page)).toBe("Working at Acme · Acme");
    expect(pageTitle("Acme widgets", page)).toBe("Acme widgets · Acme");
    expect(pageTitle("Not-Acme", page)).toBe("Not-Acme · Acme");
  });

  it("answers plain text: the head manager does the escaping", () => {
    const name = "Tom & Jerry's <shop>";
    const page = pageWith({ site: { name } });
    expect(pageTitle("", page)).toBe(name);
    expect(pageTitle("People", page)).toBe(`People · ${name}`);
    expect(pageTitle(`People | ${name}`, page)).toBe(`People | ${name}`);
  });

  it("copes with a missing site prop", () => {
    expect(pageTitle("People", pageWith({}))).toBe("People");
    expect(pageTitle("People", pageWith({ site: { name: 3 } }))).toBe("People");
    expect(pageTitle("People", pageWith({ site: null }))).toBe("People");
  });
});

function exceptionEvent(headers: Record<string, string>, status = 502) {
  const event = new CustomEvent("inertia:httpException", { cancelable: true, detail: { response: { status, headers, data: "" } } });
  return event as unknown as GlobalEvent<"httpException">;
}

describe("handleHttpException", () => {
  it("shows the Error page for non-Inertia responses instead of Inertia's injected dialog", () => {
    const replace = vi.spyOn(router, "replace").mockImplementation(() => undefined);
    const event = exceptionEvent({ "content-type": "text/html" });
    handleHttpException(event);
    expect(event.defaultPrevented).toBe(true);
    const options = replace.mock.calls[0]?.[0];
    expect(options?.component).toBe("Error");
    const props = options?.props;
    expect(typeof props).toBe("function");
    if (typeof props === "function") {
      expect(props({ site: { name: "S" } }, {})).toMatchObject({ site: { name: "S" }, status: 502 });
    }
  });

  it("leaves Inertia error pages alone", () => {
    const replace = vi.spyOn(router, "replace").mockImplementation(() => undefined);
    const event = exceptionEvent({ "x-inertia": "true" }, 403);
    handleHttpException(event);
    expect(event.defaultPrevented).toBe(false);
    expect(replace).not.toHaveBeenCalled();
  });
});

describe("handleNetworkError", () => {
  it("shows the Error page when no response arrived (e.g. a refused oversized upload)", () => {
    const replace = vi.spyOn(router, "replace").mockImplementation(() => undefined);
    const event = new CustomEvent("inertia:networkError", {
      cancelable: true,
      detail: { error: new Error("Network Error") },
    }) as unknown as GlobalEvent<"networkError">;
    handleNetworkError(event);
    expect(event.defaultPrevented).toBe(true);
    const options = replace.mock.calls[0]?.[0];
    expect(options?.component).toBe("Error");
    const props = options?.props;
    expect(typeof props).toBe("function");
    if (typeof props === "function") {
      const next = props({ site: { name: "S" } }, {}) as Record<string, unknown>;
      expect(next).toMatchObject({ site: { name: "S" }, status: NO_RESPONSE });
      expect(String(next.message)).toContain("larger than the site accepts");
    }
  });
});

describe("the Error page put in the place of another (fifty-sixth review AW1)", () => {
  it.each<[string, () => void]>([
    ["no response", () => {
      handleNetworkError(new CustomEvent("inertia:networkError", { cancelable: true }) as unknown as GlobalEvent<"networkError">);
    }],
    ["a response that is no page", () => {
      handleHttpException(exceptionEvent({ "content-type": "text/html" }));
    }],
  ])("takes what its frame shows, and nothing else of that page: %s", (_, fail) => {
    const replace = vi.spyOn(router, "replace").mockImplementation(() => undefined);
    fail();
    const props = replace.mock.calls[0]?.[0].props;
    if (typeof props !== "function") {
      throw new Error("no props");
    }
    const frame = { site: { name: "S" }, auth: { user: null }, menu: [], language: { code: "en" }, theme: { id: null } };
    const next = props({ ...frame, errors: { title: "typed" }, old: { title: "typed" }, layout: {}, entity: { title: "private" } }, {});
    expect(next).toEqual({ ...frame, errors: {}, status: expect.any(Number) as number, message: expect.any(String) as string });
    // The administration's pages have no theme.
    expect(props({ site: frame.site }, {})).not.toHaveProperty("theme");
  });
});

describe("a failure while a page is held back (fifty-eighth review AY1)", () => {
  it("does not put the Error page there, whose frame names the account", () => {
    const replace = vi.spyOn(router, "replace").mockImplementation(() => undefined);
    hold();
    const event = new CustomEvent("inertia:networkError", { cancelable: true }) as unknown as GlobalEvent<"networkError">;
    handleNetworkError(event);
    expect(event.defaultPrevented).toBe(true);
    handleHttpException(exceptionEvent({ "content-type": "text/html" }));
    expect(replace).not.toHaveBeenCalled();
    release();
    handleNetworkError(event);
    expect(replace).toHaveBeenCalledTimes(1);
  });
});

describe("boot", () => {
  it("compares this tab's history key with the others' before the client library starts, and again with the server's page", async () => {
    const watch = vi.mocked(watchHistoryKey);
    const arrives = vi.mocked(pageArrives);
    await boot();
    expect(watch).toHaveBeenCalledTimes(1);
    expect(watch.mock.invocationCallOrder[0]).toBeLessThan(createInertiaApp.mock.invocationCallOrder.at(-1) ?? 0);
    const { setup } = createInertiaApp.mock.calls.at(-1)?.[0] as {
      setup: (args: { el: HTMLElement; App: () => null; props: object }) => void;
    };
    const App = vi.fn(() => null);
    const initialPage = { component: "Error", props: {}, url: "/", clearHistory: true };
    setup({ el: document.createElement("div"), App, props: { initialPage } });
    expect(arrives).toHaveBeenCalledWith(initialPage);
    await vi.waitFor(() => {
      expect(App).toHaveBeenCalled();
    });
    expect(arrives.mock.invocationCallOrder[0]).toBeLessThan(App.mock.invocationCallOrder[0] ?? 0);
  });

  it("draws the document's page only as far as it may be shown (fifty-eighth review AY1)", async () => {
    vi.mocked(drawArrived).mockResolvedValueOnce(undefined);
    await boot();
    const { setup } = createInertiaApp.mock.calls.at(-1)?.[0] as {
      setup: (args: { el: HTMLElement; App: () => null; props: object }) => void;
    };
    const el = document.createElement("div");
    const App = vi.fn(() => null);
    setup({ el, App, props: { initialPage: pageWith({}) } });
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(App).not.toHaveBeenCalled();
  });

  it("has the whole wording before it draws a page that needs it", async () => {
    const link = document.createElement("link");
    link.setAttribute("href", "/interface/en/public.aaaaaaaaaaaaaaaa.json");
    link.setAttribute("data-messages", "");
    document.head.append(link);
    const catalogue = (m: Record<string, string>) => Promise.resolve(new Response(JSON.stringify({ lang: "en", rtl: false, m })));
    let arrives = (): void => undefined;
    const fetched = vi.fn().mockReturnValueOnce(catalogue({ plain: "Plain" })).mockReturnValueOnce(
      new Promise((resolve) => {
        arrives = () => {
          resolve(catalogue({ plain: "Plain", special: "Special" }));
        };
      }),
    );
    vi.stubGlobal("fetch", fetched);
    await boot();
    const { resolve } = createInertiaApp.mock.calls.at(-1)?.[0] as { resolve: (name: string, page: unknown) => Promise<unknown> };
    const page = { component: "Error", props: {}, url: "/account/security", version: "assets~bbbbbbbbbbbbbbbb", wholeWording: true };
    let resolved = false;
    const component = resolve("Error", page).then((found) => {
      resolved = true;
      return found;
    });
    await new Promise((done) => setTimeout(done, 50));
    expect(resolved).toBe(false);
    arrives();
    await expect(component).resolves.toBeTypeOf("function");
    expect(fetched).toHaveBeenLastCalledWith("/interface/en/public.bbbbbbbbbbbbbbbb.json", { credentials: "same-origin" });
    // Those outside the page's tree (a failed visit's message) are the same.
    expect(fallbackMessages().format("special")).toBe("Special");
    link.remove();
    vi.unstubAllGlobals();
  });

  it("configures Inertia: pages, layouts, titles, CSRF, CSP-safe progress", async () => {
    const on = vi.spyOn(router, "on");
    await boot();
    expect(on).toHaveBeenCalledWith("httpException", handleHttpException);
    expect(on).toHaveBeenCalledWith("networkError", handleNetworkError);
    const options = createInertiaApp.mock.calls[0]?.[0] as {
      http: unknown;
      progress: { includeCSS: boolean };
      title: unknown;
      resolve: (name: string) => Promise<unknown>;
      setup: (args: { el: HTMLElement; App: () => null; props: object }) => void;
    };
    expect(options.http).toBeInstanceOf(SiteHttpClient);
    expect(options.http).toMatchObject(HTTP_OPTIONS);
    expect(HTTP_OPTIONS).toEqual({ xsrfCookieName: "XSRF-TOKEN", xsrfHeaderName: "X-XSRF-TOKEN" });
    expect(options.progress.includeCSS).toBe(false);
    expect(options.title).toBe(pageTitle);
    await expect(options.resolve("Error")).resolves.toBeTypeOf("function");
    const el = document.createElement("div");
    document.body.append(el);
    const App = vi.fn(() => null);
    options.setup({ el, App, props: {} });
    await vi.waitFor(() => {
      expect(App).toHaveBeenCalled();
    });
  });
});
