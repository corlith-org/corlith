import { describe, expect, it, vi } from "vitest";

const createServer = vi.hoisted(() => vi.fn());
vi.mock("@inertiajs/react/server", () => ({ default: createServer }));

describe("the render service entry", () => {
  it("serves renderPage on loopback port 13714 by default", async () => {
    const { DEFAULT_PORT, listenOptions } = await import("./ssr");
    const { renderPage } = await import("./render");
    expect(createServer).toHaveBeenCalledTimes(1);
    expect(createServer.mock.calls[0]?.[0]).toBe(renderPage);
    expect(DEFAULT_PORT).toBe(13714);
    expect(listenOptions({})).toEqual({ host: "127.0.0.1", port: 13714 });
    expect(listenOptions({ SSR_HOST: "0.0.0.0", SSR_PORT: "4000" })).toEqual({ host: "0.0.0.0", port: 4000 });
    for (const bad of ["0", "70000", "x", "1.5"]) {
      expect(listenOptions({ SSR_PORT: bad }).port).toBe(13714);
    }
  });
});
