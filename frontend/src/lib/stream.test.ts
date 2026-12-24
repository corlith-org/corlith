import { afterEach, describe, expect, it, vi } from "vitest";
import { StreamError, ndjsonLines, postJson, postStream, xsrfToken } from "./stream";

function body(chunks: string[]): ReadableStream<Uint8Array> {
  const encoder = new TextEncoder();
  return new ReadableStream({
    start(controller) {
      for (const chunk of chunks) {
        controller.enqueue(encoder.encode(chunk));
      }
      controller.close();
    },
  });
}

async function collect(stream: ReadableStream<Uint8Array>): Promise<unknown[]> {
  const out: unknown[] = [];
  for await (const line of ndjsonLines(stream)) {
    out.push(line);
  }
  return out;
}

afterEach(() => {
  document.cookie = "XSRF-TOKEN=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/";
});

describe("xsrfToken", () => {
  it("reads and decodes the cookie", () => {
    expect(xsrfToken("a=1; XSRF-TOKEN=ab%3D%3D; b=2")).toBe("ab==");
    expect(xsrfToken("XSRF-TOKEN=x=y")).toBe("x=y");
    expect(xsrfToken("a=1")).toBeNull();
    expect(xsrfToken("XSRF-TOKEN=%E0%A4%A")).toBeNull();
  });
});

describe("ndjsonLines", () => {
  it("splits lines across chunks, skips blanks and keeps a final unterminated line", async () => {
    expect(await collect(body(['{"a":', '1}\n\n{"b":2}\n', '{"c"', ":3}"]))).toEqual([{ a: 1 }, { b: 2 }, { c: 3 }]);
    // Multi-byte characters split across chunks decode correctly.
    const bytes = new TextEncoder().encode('{"t":"é"}\n');
    const split = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(bytes.slice(0, 7));
        controller.enqueue(bytes.slice(7));
        controller.close();
      },
    });
    expect(await collect(split)).toEqual([{ t: "é" }]);
    expect(await collect(body(["  \n"]))).toEqual([]);
  });
});

describe("postJson", () => {
  it("posts JSON with the CSRF header and returns the answer", async () => {
    document.cookie = "XSRF-TOKEN=abc; path=/";
    const fetch = vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response('{"ok":true}', { headers: { "Content-Type": "application/json" } }));
    expect(await postJson("/p", { a: 1 })).toEqual({ ok: true });
    const init = fetch.mock.calls[0]?.[1];
    expect(init?.headers).toEqual({ "Content-Type": "application/json", Accept: "application/json", "X-XSRF-TOKEN": "abc" });
    expect(init?.body).toBe('{"a":1}');
  });

  it("rejects with the server's refusal", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response('{"error":{"message":"No","fields":{"value":["Too long"]}}}', { status: 422 }),
    );
    const error = await postJson("/p", {}).catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(StreamError);
    expect((error as StreamError).fields).toEqual({ value: ["Too long"] });
  });
});

/** Forty-sixth review AM5: as the site's forms, which Inertia sends. */
describe("a refusal for the token alone", () => {
  const refused = (code: string) => () => {
    document.cookie = "XSRF-TOKEN=fresh; path=/";
    return Promise.resolve(new Response(JSON.stringify({ error: { code, message: "No." } }), { status: 403 }));
  };
  const tokens = (calls: Parameters<typeof globalThis.fetch>[]) => calls.map(([, init]) => (init?.headers as Record<string, string>)["X-XSRF-TOKEN"]);

  it("is answered by sending the same once more with the new token", async () => {
    document.cookie = "XSRF-TOKEN=old; path=/";
    const fetch = vi.spyOn(globalThis, "fetch").mockImplementationOnce(refused("csrf")).mockResolvedValueOnce(new Response('{"ok":true}'));
    await expect(postJson("/p", { typed: "once" })).resolves.toEqual({ ok: true });
    expect(tokens(fetch.mock.calls)).toEqual(["old", "fresh"]);
    expect(fetch.mock.calls.map(([, init]) => init?.body)).toEqual(['{"typed":"once"}', '{"typed":"once"}']);
  });

  it("is answered so for a stream too, and shown when it comes a second time", async () => {
    const fetch = vi.spyOn(globalThis, "fetch").mockImplementation(refused("csrf"));
    await expect(postStream("/s", {}, () => undefined)).rejects.toMatchObject({ status: 403, message: "No." });
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it("is told from every other refusal, which is shown at once", async () => {
    const fetch = vi.spyOn(globalThis, "fetch").mockImplementation(refused("forbidden"));
    await expect(postJson("/p", {})).rejects.toMatchObject({ status: 403, message: "No." });
    expect(fetch).toHaveBeenCalledTimes(1);
  });
});

describe("postStream", () => {
  it("sends JSON without a CSRF header when there is no cookie", async () => {
    const fetch = vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(body(['{"type":"text","text":"x"}\n']), { headers: { "Content-Type": "application/x-ndjson" } }),
    );
    const events: unknown[] = [];
    await postStream("/s", { a: 1 }, (event) => events.push(event));
    expect(events).toEqual([{ type: "text", text: "x" }]);
    const init = fetch.mock.calls[0]?.[1];
    expect(init?.headers).toEqual({ "Content-Type": "application/json", Accept: "application/x-ndjson, application/json" });
    expect(init?.redirect).toBe("manual");
  });

  it("rejects refusals with the server's message and fields", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(JSON.stringify({ error: { message: "Nope.", fields: { a: ["bad"], b: "worse", c: 3 } } }), { status: 403 }),
    );
    const error = await postStream("/s", {}, () => undefined).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(StreamError);
    expect(error).toMatchObject({ message: "Nope.", status: 403, fields: { a: ["bad"], b: ["worse"] } });
  });

  it("explains refusals without a JSON report, expired sessions and non-streamed answers", async () => {
    const fetch = vi.spyOn(globalThis, "fetch");
    fetch.mockResolvedValueOnce(new Response("<html>", { status: 500 }));
    await expect(postStream("/s", {}, () => undefined)).rejects.toMatchObject({ message: "The server answered 500.", fields: {} });
    fetch.mockResolvedValueOnce(new Response(null, { status: 401 }));
    await expect(postStream("/s", {}, () => undefined)).rejects.toMatchObject({ message: expect.stringContaining("session has ended") as unknown });
    fetch.mockResolvedValueOnce(new Response("<html>", { status: 200, headers: { "Content-Type": "text/html" } }));
    await expect(postStream("/s", {}, () => undefined)).rejects.toMatchObject({ message: "The server did not answer with progress events." });
    fetch.mockResolvedValueOnce(new Response(null, { status: 200, headers: { "Content-Type": "application/x-ndjson" } }));
    await expect(postStream("/s", {}, () => undefined)).rejects.toBeInstanceOf(StreamError);
  });
});
