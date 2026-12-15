/**
 * CSRF: the server requires `X-XSRF-TOKEN` (mirroring the `XSRF-TOKEN` cookie) on unsafe
 * methods. These tests drive Inertia's real HTTP client, configured exactly as `boot()`
 * configures it, and inspect the XMLHttpRequest it sends.
 */
import { XhrHttpClient } from "@inertiajs/core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { HTTP_OPTIONS } from "./app";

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
  const client = new XhrHttpClient(HTTP_OPTIONS);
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
