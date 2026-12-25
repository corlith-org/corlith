import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { accountPlace, PREFS_URL, PrefsStore, readPrefs, USUAL } from "./prefs";

const sent = vi.fn<typeof fetch>(() => Promise.resolve(new Response("{}")));
beforeEach(() => {
  sent.mockClear();
  vi.stubGlobal("fetch", sent);
});
afterEach(() => {
  vi.unstubAllGlobals();
});

describe("preferences", () => {
  it("are kept with the account, several changes at once, and come back", async () => {
    const store = new PrefsStore(accountPlace({}));
    const heard = vi.fn();
    store.subscribe(heard);
    store.set({ scheme: "dark", keepFormatting: true });
    store.toggle("favourites", "button");
    expect(heard).toHaveBeenCalledTimes(2);
    await vi.waitFor(() => { expect(sent).toHaveBeenCalledTimes(1); });
    expect(sent.mock.calls[0]?.[0]).toBe(PREFS_URL);
    const { prefs } = JSON.parse(sent.mock.calls[0]?.[1]?.body as string) as { prefs: Record<string, unknown> };
    expect(new PrefsStore(accountPlace(prefs)).get()).toEqual({ ...USUAL, scheme: "dark", keepFormatting: true, favourites: ["button"] });
    expect(new PrefsStore(accountPlace({})).get()).toEqual(USUAL);
    store.toggle("favourites", "button");
    expect(store.get().favourites).toEqual([]);
  });

  it("are sent at once and in order, and to the end when the page is left", async () => {
    let answer = () => undefined as unknown;
    sent.mockImplementationOnce(() => new Promise((done) => { answer = () => { done(new Response("{}")); }; }));
    const store = new PrefsStore(accountPlace({}));
    const bodies = () => sent.mock.calls.map(([, init]) => /"scheme":"(\w+)"/.exec(init?.body as string)?.[1]);
    store.set({ scheme: "dark" });
    await vi.waitFor(() => { expect(bodies()).toEqual(["dark"]); });
    expect(sent.mock.calls[0]?.[1]).toMatchObject({ keepalive: true });
    // One after the other, only the last of those that wait.
    store.set({ scheme: "system" });
    store.set({ scheme: "light" });
    await Promise.resolve();
    expect(bodies()).toEqual(["dark"]);
    answer();
    await vi.waitFor(() => { expect(bodies()).toEqual(["dark", "light"]); });
    // Left with one still waiting.
    sent.mockImplementationOnce(() => new Promise(() => undefined));
    await vi.waitFor(() => { store.set({ scheme: "dark" }); expect(bodies()).toHaveLength(3); });
    store.set({ scheme: "system" });
    dispatchEvent(new Event("pagehide"));
    dispatchEvent(new Event("pagehide"));
    expect(bodies()).toEqual(["dark", "light", "dark", "system"]);
  });

  it("anything unreadable is the usual", () => {
    for (const text of [null, "", "{", "3", "[]", '{"side":"left","guides":"yes","favourites":3}']) {
      expect(readPrefs(text)).toEqual(USUAL);
    }
    expect(readPrefs('{"favourites":["a",1]}').favourites).toEqual(["a"]);
  });

  it("the colours of the chosen scheme are the admin's own", () => {
    const colours = (css: string, from: string): Record<string, string> => {
      const start = css.indexOf(from);
      return Object.fromEntries([...css.slice(start, css.indexOf("}", start)).matchAll(/(--color-[a-z-]+): ([^;]+);/g)].map((match) => [match[1] ?? "", match[2] ?? ""]));
    };
    const tokens = readFileSync("src/styles/tokens.css", "utf8");
    const own = readFileSync("src/design/prefs/tools.css", "utf8");
    const light = colours(own, ':root[data-design-scheme="light"]');
    expect(Object.keys(light).length).toBeGreaterThan(10);
    expect(light).toEqual(colours(tokens, ":root {"));
    expect(colours(own, ':root[data-design-scheme="dark"]')).toEqual(colours(tokens, "@media (prefers-color-scheme: dark)"));
  });
});
