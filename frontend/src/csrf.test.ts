/**
 * CSRF: the server requires `X-XSRF-TOKEN` (mirroring the `XSRF-TOKEN` cookie) on unsafe
 * methods. These tests drive Inertia's real HTTP client, configured exactly as `boot()`
 * configures it, and inspect the XMLHttpRequest it sends.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { HTTP_OPTIONS, SiteHttpClient } from "./lib/csrf";

interface Sent {
  method: string;
  url: string;
  headers: Record<string, string>;
  body: unknown;
}

let sent: Sent[] = [];

beforeEach(() => {
  sent = [];
  document.cookie = "XSRF-TOKEN=tok%2Fen%3D%3D; path=/";
  vi.spyOn(XMLHttpRequest.prototype, "open").mockImplementation(function open(this: XMLHttpRequest, method: string, url: string | URL) {
    sent.push({ method, url: String(url), headers: {}, body: undefined });
  });
  vi.spyOn(XMLHttpRequest.prototype, "setRequestHeader").mockImplementation(function setHeader(name: string, value: string) {
    const request = sent.at(-1);
    if (request) {
      request.headers[name] = value;
    }
  });
  vi.spyOn(XMLHttpRequest.prototype, "send").mockImplementation(function send(body?: Document | XMLHttpRequestBodyInit | null) {
    const request = sent.at(-1);
    if (request) {
      request.body = body;
    }
  });
});

afterEach(() => {
  document.cookie = "XSRF-TOKEN=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/";
});

async function request(method: string, url: string, data?: unknown): Promise<Sent> {
  const client = new SiteHttpClient(HTTP_OPTIONS);
  void client.request({ method: method as "post", url, data });
  await vi.waitFor(() => {
    expect(sent.at(-1)?.body).not.toBeUndefined();
  });
  const last = sent.at(-1);
  if (!last) {
    throw new Error("no request");
  }
  return last;
}

describe("CSRF header", () => {
  it.each(["post", "put", "delete"])("is sent on %s with JSON bodies", async (method) => {
    const req = await request(method, "/admin/content/content/1", { title: "x" });
    expect(req.method).toBe(method.toUpperCase());
    expect(req.headers["X-XSRF-TOKEN"]).toBe("tok/en==");
  });

  it("is sent on the multipart plugin upload", async () => {
    const body = new FormData();
    body.append("package", new Blob(["data"]), "plugin.tar.gz");
    const req = await request("post", "/admin/plugins", body);
    expect(req.body).toBe(body);
    expect(req.headers["X-XSRF-TOKEN"]).toBe("tok/en==");
    expect(req.headers["Content-Type"]).toBeUndefined();
  });

  it("is never sent to another origin", async () => {
    const req = await request("post", "https://evil.example/collect", { a: 1 });
    expect(req.headers["X-XSRF-TOKEN"]).toBeUndefined();
  });

  it("is omitted when the cookie is absent", async () => {
    document.cookie = "XSRF-TOKEN=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/";
    const req = await request("post", "/login", { identifier: "a", password: "b" });
    expect(req.headers["X-XSRF-TOKEN"]).toBeUndefined();
  });
});

/** The server leads back there when it refuses the input, also from a page that sends no `Referer`. */
describe("the page a form is sent from", () => {
  afterEach(() => {
    window.history.replaceState(null, "", "/");
  });

  it("is named by path and query, on every request that changes something here", async () => {
    window.history.replaceState(null, "", "/admin/security?tab=codes#new");
    for (const [method, url, from] of [
      ["post", "/admin/security/password", "/admin/security?tab=codes"],
      ["delete", "/admin/security/key", "/admin/security?tab=codes"],
      ["post", "https://evil.example/collect", undefined],
    ] as const) {
      sent = [];
      expect((await request(method, url, { a: 1 })).headers["X-Corlith-From"]).toBe(from);
    }
  });
});

/** Review 46 AM5: a request refused only for its token is sent once more, as it was. */
describe("a refusal for the token alone", () => {
  type Answer = { status: number; body: unknown; inertia?: boolean; token?: string };
  const refusal = (code: string): Answer => ({ status: 403, body: { component: "Error", props: { status: 403, message: "No.", code } }, token: "fresh" });
  const accepted: Answer = { status: 200, body: { component: "Auth/Login", props: {} } };

  /** Answer the requests in order, each with the cookie its answer sets. */
  function answering(...answers: Answer[]): void {
    vi.spyOn(XMLHttpRequest.prototype, "send").mockImplementation(function send(this: XMLHttpRequest, body?: Document | XMLHttpRequestBodyInit | null) {
      const request = sent.at(-1);
      if (request) {
        request.body = body;
      }
      const answer = answers[sent.length - 1];
      if (answer === undefined) {
        throw new Error("one request too many");
      }
      if (answer.token !== undefined) {
        document.cookie = `XSRF-TOKEN=${answer.token}; path=/`;
      }
      const text = typeof answer.body === "string" ? answer.body : JSON.stringify(answer.body);
      Object.defineProperty(this, "status", { value: answer.status });
      Object.defineProperty(this, "responseText", { value: text });
      this.getAllResponseHeaders = () => (answer.inertia === false ? "content-type: application/json" : "x-inertia: true");
      queueMicrotask(() => {
        this.onload?.(new ProgressEvent("load"));
      });
    });
  }

  const typed = { identifier: "ada", password: "typed once" };
  const submit = (data: unknown = typed) => new SiteHttpClient(HTTP_OPTIONS).request({ method: "post", url: "/login", data });

  it("is answered by sending the same input with the new token", async () => {
    answering(refusal("csrf"), accepted);
    await expect(submit()).resolves.toMatchObject({ status: 200 });
    expect(sent.map((request) => request.headers["X-XSRF-TOKEN"])).toEqual(["tok/en==", "fresh"]);
    expect(sent.map((request) => request.body)).toEqual([JSON.stringify(typed), JSON.stringify(typed)]);
    expect(sent.map(({ method, url }) => `${method} ${url}`)).toEqual(["POST /login", "POST /login"]);
  });

  it("sends an upload again too", async () => {
    answering(refusal("csrf"), accepted);
    const body = new FormData();
    body.append("package", new Blob(["data"]), "plugin.tar.gz");
    await submit(body);
    expect(sent.map((request) => request.body)).toEqual([body, body]);
  });

  it("is shown when it comes a second time: never a third request", async () => {
    answering(refusal("csrf"), refusal("csrf"), accepted);
    await expect(submit()).rejects.toMatchObject({ response: { status: 403 } });
    expect(sent).toHaveLength(2);
  });

  /** Fifty-second review AS2: the second attempt may still name the session that is gone. */
  it("sends a sign-out a third time, with the cookies the second refusal set, and no more", async () => {
    const signOut = () => new SiteHttpClient(HTTP_OPTIONS).request({ method: "post", url: new URL("/logout", window.location.href).href, data: {} });
    // The first refusal is the sign-out's own: it sets no cookie.
    const late = { ...refusal("csrf"), token: undefined };
    answering(late, refusal("csrf"), accepted);
    await expect(signOut()).resolves.toMatchObject({ status: 200 });
    expect(sent.map((request) => request.headers["X-XSRF-TOKEN"])).toEqual(["tok/en==", "tok/en==", "fresh"]);
    expect(sent.every(({ method, url }) => method === "POST" && new URL(url).pathname === "/logout")).toBe(true);

    // Refused still: shown, since nobody knows whether they are signed out.
    sent = [];
    answering(refusal("csrf"), refusal("csrf"), refusal("csrf"), accepted);
    await expect(signOut()).rejects.toMatchObject({ response: { status: 403 } });
    expect(sent).toHaveLength(3);
  });

  it.each<[string, Answer]>([
    ["another code", refusal("forbidden")],
    ["no code", { status: 403, body: { component: "Error", props: { status: 403 } } }],
    ["another status", { ...refusal("csrf"), status: 500 }],
    ["another page", { status: 403, body: { component: "Admin/Plugins/Page", props: { code: "csrf" } } }],
    ["an answer that is no page", { ...refusal("csrf"), inertia: false }],
    ["a body that is no JSON", { status: 403, body: "<p>csrf</p>" }],
    ["an empty page", { status: 403, body: null }],
  ])("does not repeat %s", async (_, answer) => {
    answering(answer, accepted);
    await expect(submit()).rejects.toMatchObject({ response: { status: answer.status } });
    expect(sent).toHaveLength(1);
  });

  it("does not repeat a request that got no answer", async () => {
    vi.spyOn(XMLHttpRequest.prototype, "send").mockImplementation(function send(this: XMLHttpRequest) {
      queueMicrotask(() => {
        this.onerror?.(new ProgressEvent("error"));
      });
    });
    await expect(submit()).rejects.toThrow("Network error");
    expect(sent).toHaveLength(1);
  });
});
