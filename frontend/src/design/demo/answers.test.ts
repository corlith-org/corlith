import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { siteBackend } from "../save/backend";
import { ownBackend } from "../own/backend";
import { bringIn } from "../library/files";
import { filesFrom, namesOf, uploadRules } from "../library/pages";
import { broughtIn } from "../starters/pictures";
import { siteStylesBackend } from "../site/backend";
import { postJson } from "../../lib/stream";
import { setUploader } from "../../lib/upload";
import { t } from "../../test/messages";
import { answering, shutOff } from "./answers";
import { DRAWN, FILES } from "./files";
import { KEPT_AS, Keeper } from "./keep";
import { ITEM } from "./props";
import { samplePage } from "./sample";

const OWN = new URL("https://example.org/page-designer/try/");
const asker = { version: null, item: ITEM };
/** The browser's own `fetch`: what arrives here would have left the page. */
let network: ReturnType<typeof vi.fn<typeof fetch>>;
let keeper: Keeper;

beforeEach(() => {
  window.localStorage.clear();
  network = vi.fn<typeof fetch>(() => Promise.resolve(new Response("file")));
  keeper = new Keeper();
  vi.stubGlobal("fetch", answering(ITEM, keeper, OWN, network));
});
afterEach(() => {
  vi.unstubAllGlobals();
  setUploader();
});

describe("the demo's answers", () => {
  it("keep a draft in the browser, and send nothing", async () => {
    const value = samplePage();
    const saved = await siteBackend(ITEM, "body", null).saveDraft(value, "r1", false);
    expect(saved.conflict).toBe(false);
    expect(new Keeper().read()).toEqual({ value, saved_at: saved.saved_at });
    expect(network).not.toHaveBeenCalled();
  });

  it("know the demo's drawings, no other file, and nothing of a site", async () => {
    const answer = await filesFrom(asker, 0);
    expect(answer).toEqual({ found: { files: Object.values(FILES), next: null } });
    expect((await uploadRules(asker))?.allowed).toBe(false);
    expect(await ownBackend.list()).toEqual([]);
    expect(await namesOf(asker, "menus")).toEqual({ missing: "refused" });
    expect(network).not.toHaveBeenCalled();
  });

  it("refuse publishing, site styles and whatever else is asked", async () => {
    await expect(siteBackend(ITEM, "body", null).publish(samplePage(), "r1", true)).rejects.toThrow();
    const styles = { version: 1, colours: [], fonts: [], type_styles: [], sizes: [], shared: [], elements: {}, devices: [] } as const;
    expect((await siteStylesBackend.save({ ...styles } as never, { ...styles } as never)).done).toBe(false);
    for (const url of ["/logout", "/admin/people", "https://example.org/", "https://elsewhere.example/x", "//elsewhere.example/x", "assets/../../../admin/people", "/page-designer/try/assets/%2e%2e/%2e%2e/%2e%2e/admin/people"]) {
      expect((await fetch(url)).status, url).toBe(403);
      await expect(postJson(url, {}), url).rejects.toThrow();
    }
    // Not even its own files take a request that would change something.
    expect((await fetch("assets/a.js", { method: "POST" })).status).toBe(403);
    expect((await fetch(new Request("https://example.org/admin", { method: "DELETE" }))).status).toBe(403);
    expect(network).not.toHaveBeenCalled();
  });

  it("fetch the demo's own files, without cookies", async () => {
    await fetch("./assets/hills.webp", { credentials: "include" });
    expect(network).toHaveBeenCalledExactlyOnceWith("https://example.org/page-designer/try/assets/hills.webp", { credentials: "omit", redirect: "error" });
  });
});

describe("a page that was shut off", () => {
  it("has no way to the network left, and cannot get one back", () => {
    const ways = ["XMLHttpRequest", "WebSocket", "EventSource"] as const;
    const beacon = vi.fn();
    const view = { fetch: network, navigator: { sendBeacon: beacon }, XMLHttpRequest, WebSocket, EventSource: vi.fn() } as unknown as Window & typeof globalThis;
    shutOff(view, ITEM, keeper, OWN);
    for (const way of ways) {
      expect(() => new view[way]("https://example.org/"), way).toThrow("sends nothing");
    }
    expect(view.navigator.sendBeacon("https://example.org/", "x")).toBe(false);
    expect(beacon).not.toHaveBeenCalled();
    expect(() => { view.fetch = network; }).toThrow();
    expect(network).not.toHaveBeenCalled();
  });

  it("takes the starters' drawings from the library, and no file of the visitor", async () => {
    shutOff({ fetch: network, navigator: {} } as unknown as Window & typeof globalThis, ITEM, keeper, OWN);
    // The build puts the drawings among the demo's own files; here they have the sources' addresses.
    vi.stubGlobal("fetch", network);
    expect(await broughtIn(["hills", "table"], t)).toEqual({ pictures: { hills: DRAWN.hills, table: DRAWN.table }, problem: null });
    const mine = await bringIn(new File(["x"], "holiday.jpg", { type: "image/jpeg" }), "image", t);
    expect(mine).toEqual({ problem: "Your own pictures come with your own site. Here you have these drawings to play with." });
  });
});

describe("what is kept", () => {
  const put = (text: string) => { window.localStorage.setItem(KEPT_AS, text); };

  it("is left out when it is no page of this demo", () => {
    const good = { form: 1, value: samplePage(), saved_at: "2026-12-27T10:00:00Z" };
    put(JSON.stringify(good));
    expect(new Keeper().read()?.value).toEqual(good.value);
    const bad: unknown[] = [null, [], 7, {}, { ...good, form: 2 }, { ...good, saved_at: "soon" }, { ...good, value: null }, { ...good, value: { parts: "x" } }, { ...good, value: { parts: [{ kind: "rocket", id: "a" }] } }, { ...good, value: { parts: [null] } }];
    for (const one of bad) {
      put(JSON.stringify(one));
      expect(new Keeper().read(), JSON.stringify(one)).toBeNull();
    }
    put("{");
    expect(new Keeper().read()).toBeNull();
  });

  it("is forgotten by Start again, also by what would still be written on the way out", () => {
    keeper.write(samplePage());
    keeper.forget();
    keeper.write(samplePage());
    expect(window.localStorage.getItem(KEPT_AS)).toBeNull();
  });

  it("says so where the browser stores nothing, and the work goes on", () => {
    const full = new Keeper({ getItem: () => null, setItem: () => { throw new Error("full"); }, removeItem: () => undefined });
    const told = vi.fn();
    full.subscribe(told);
    expect(full.works()).toBe(true);
    expect(full.write(samplePage()).saved_at).not.toBe("");
    expect(full.works()).toBe(false);
    expect(told).toHaveBeenCalledOnce();
    expect(new Keeper(null).works()).toBe(false);
  });
});
