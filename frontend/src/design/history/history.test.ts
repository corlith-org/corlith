import { afterEach, describe, expect, it, vi } from "vitest";
import { BAKERY, designProps } from "../../test/design";
import type { DesignedComposition } from "../../types/design";
import { openDocument } from "../store/document";
import { DesignStore } from "../store/store";
import { compareVersions, same } from "./compare";
import { restoreCommand } from "./restore";
import { siteVersions, VersionError } from "./revisions";

const storeOf = (value: DesignedComposition) => new DesignStore(value, { followed: null });

/** A later version: words, look and name changed, parts moved, removed and added. */
function later() {
  const store = storeOf(BAKERY);
  store.run({ do: "set_content", id: "h1", part: { kind: "heading", id: "h1", level: 2, text: [{ text: "Bread" }] } });
  store.run({ do: "set_style", target: { part: "hero", area: "self" }, values: { padding: null } });
  store.run({ do: "set_part", id: "cols", values: { name: "Hours" } });
  store.run({ do: "move", ids: ["last"], to: { parent: null, slot: 0, index: 0 } });
  store.run({ do: "remove", ids: ["tabs"] });
  store.run({ do: "insert", place: { parent: "hero", slot: 0, index: 0 }, parts: [{ kind: "box", id: "new", parts: [{ kind: "spacer", id: "gap" }] }], design: {} });
  return store;
}

describe("compareVersions", () => {
  it("names each part once, and what happened to it", () => {
    const { changes, page } = compareVersions(storeOf(BAKERY).doc, later().doc);
    const how = Object.fromEntries(changes.map(({ id, in: version, inside, ...rest }) => [id, [version, inside, ...Object.entries(rest).flatMap(([name, is]) => (is ? [name] : []))]]));
    expect(how).toEqual({
      last: ["newer", 0, "moved"],
      hero: ["newer", 0, "look"],
      new: ["newer", 1, "added"],
      h1: ["newer", 0, "content"],
      cols: ["newer", 0, "settings"],
      tabs: ["older", 2, "removed"],
    });
    expect(page).toBe(false);
  });

  it("finds nothing between equal ones, and only what really moved", () => {
    const { doc } = storeOf(BAKERY);
    expect(compareVersions(doc, storeOf(structuredClone(BAKERY)).doc)).toEqual({ changes: [], page: false });
    const store = storeOf(BAKERY);
    store.run({ do: "move", ids: ["hero"], to: { parent: null, slot: 0, index: 4 } });
    expect(compareVersions(doc, store.doc).changes.map(({ id }) => id)).toEqual(["hero"]);
    expect(same({ a: 1, b: undefined }, { a: 1 })).toBe(true);
    expect(same([1], { 0: 1 })).toBe(false);
  });
});

describe("compareVersions, of what holds parts", () => {
  it("a part that went to another holder moved, and the page's own settings are told apart", () => {
    const store = storeOf(BAKERY);
    store.run({ do: "move", ids: ["h1"], to: { parent: "cols", slot: 1, index: 0 } });
    expect(compareVersions(storeOf(BAKERY).doc, store.doc)).toMatchObject({ changes: [{ id: "h1", moved: true, content: false }], page: false });
    store.run({ do: "set_page", values: { hide_title: true } });
    expect(compareVersions(storeOf(BAKERY).doc, store.doc).page).toBe(true);
  });
  it("tabs that change places take their parts along: only the tabs changed", () => {
    const store = storeOf(BAKERY);
    const { items } = BAKERY.parts[2] as Extract<(typeof BAKERY.parts)[number], { kind: "tabs" }>;
    const turned = openDocument({ ...BAKERY, parts: BAKERY.parts.map((part) => (part.kind === "tabs" ? { ...part, items: [...items].reverse() } : part)) }, null);
    expect(compareVersions(store.doc, turned).changes).toMatchObject([{ id: "tabs", content: true, moved: false }]);
  });
  it("a part taken out of a removed holder moved, and is not counted as lost with it", () => {
    const store = storeOf(BAKERY);
    store.run({ do: "move", ids: ["tp1"], to: { parent: null, slot: 0, index: 0 } });
    store.run({ do: "remove", ids: ["tabs"] });
    const { changes } = compareVersions(storeOf(BAKERY).doc, store.doc);
    expect(changes.map(({ id, moved, removed, inside }) => [id, moved, removed, inside])).toEqual([["tp1", true, false, 0], ["tabs", false, true, 1]]);
  });
});

describe("restoreCommand", () => {
  it("puts the earlier version on the page as one step, and undo gives the present work back to the byte", () => {
    const store = later();
    const present = JSON.stringify(store.value());
    const steps = store.undos.length;
    const command = restoreCommand(store.doc, storeOf(BAKERY).doc);
    expect(command).not.toBeNull();
    expect(store.run(command!, { name: "restore" })).toEqual({ done: true });
    expect(store.value()).toEqual(BAKERY);
    expect(store.undos).toHaveLength(steps + 1);
    store.undo();
    expect(JSON.stringify(store.value())).toBe(present);
    store.redo();
    expect(store.value()).toEqual(BAKERY);
  });

  it("brings the page's own look and settings back, and an empty page too", () => {
    const store = storeOf({ ...BAKERY, design: { ...BAKERY.design!, page: { frame: "blank", styles: { base: { padding: [{ length: 8000, unit: "px" }] } } } } });
    const empty = openDocument({ parts: [] }, null);
    store.run(restoreCommand(store.doc, empty)!);
    expect(store.value().parts).toEqual([]);
    expect(store.doc.page?.frame).toBeUndefined();
    expect(JSON.stringify(store.value())).not.toContain("8000");
    expect(restoreCommand(store.doc, empty)).toBeNull();
  });
});

describe("siteVersions", () => {
  afterEach(() => { vi.unstubAllGlobals(); });
  const source = siteVersions(designProps().item, "body");
  const answer = (body: unknown, status = 200) => {
    const fetch = vi.fn(() => Promise.resolve(new Response(JSON.stringify(body), { status })));
    vi.stubGlobal("fetch", fetch);
    return fetch;
  };

  it("asks for the list and for one version, and reads only what it knows", async () => {
    const fetch = answer({ revisions: [{ id: "r1", created_at: "2026-12-20T10:00:00Z", author: "Ada", message: "", current: true, secret: 1 }, { id: 3 }] });
    await expect(source.list()).resolves.toEqual([{ id: "r1", created_at: "2026-12-20T10:00:00Z", author: "Ada", message: "", current: true, pending: false }]);
    expect(fetch.mock.calls[0]).toMatchObject(["/admin/content/content/0190a000-0000-7000-8000-000000000001/design/revisions?field=body", {}]);
    const one = answer({ value: BAKERY });
    await expect(source.read("r1")).resolves.toEqual({ value: BAKERY, followed: null });
    expect(one.mock.calls[0]).toMatchObject(["/admin/content/content/0190a000-0000-7000-8000-000000000001/design/revisions/r1?field=body", {}]);
  });

  it("says why there is none", async () => {
    const why = async () => source.list().then(() => null, (error: unknown) => (error instanceof VersionError ? error.reason : error));
    answer({}, 404);
    expect(await why()).toBe("missing");
    answer({}, 401);
    expect(await why()).toBe("signed_out");
    answer({}, 500);
    expect(await why()).toBe("unreachable");
    answer({ revisions: 3 });
    expect(await why()).toBe("unreachable");
    vi.stubGlobal("fetch", () => Promise.reject(new TypeError("offline")));
    expect(await why()).toBe("unreachable");
  });
});
