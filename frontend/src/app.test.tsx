import type { GlobalEvent, Page } from "@inertiajs/core";
import { router } from "@inertiajs/react";
import { describe, expect, it, vi } from "vitest";

const createInertiaApp = vi.hoisted(() => vi.fn<(options: unknown) => Promise<void>>(() => Promise.resolve()));
vi.mock("@inertiajs/react", async (importOriginal) => {
  const actual = await importOriginal<Record<string, unknown>>();
  return { ...actual, createInertiaApp };
});

const { boot, escapeHtml, handleHttpException, handleNetworkError, NO_RESPONSE, pageTitle, resolvePage } = await import("./app");

const pageWith = (props: Record<string, unknown>): Page => ({ props } as unknown as Page);

const { HTTP_OPTIONS, SiteHttpClient } = await import("./lib/csrf");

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

  it("escapes the site name: the head manager parses the title as HTML", () => {
    const page = pageWith({ site: { name: "</title><meta http-equiv=\"refresh\"> & 'co'" } });
    const escaped = "&#60;/title&#62;&#60;meta http-equiv=&#34;refresh&#34;&#62; &#38; &#39;co&#39;";
    expect(pageTitle("", page)).toBe(escaped);
    expect(pageTitle("News &amp; views", page)).toBe(`News &amp; views · ${escaped}`);
    expect(escapeHtml("plain")).toBe("plain");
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

describe("boot", () => {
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
