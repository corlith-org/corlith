import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Translate } from "../../hooks/useMessages";
import { ENGLISH } from "../../test/messages";
import { BAKERY } from "../../test/design";
import type { DesignedComposition } from "../../types/design";
import { siblingsAt } from "../store/document";
import { DesignStore } from "../store/store";
import { DesignActions } from "./actions";
import { canvasArrow, historyKey, partKey, type KeyPress } from "./keys";

const t: Translate = (id, args) => ENGLISH.format(id, args);
let store: DesignStore;
let actions: DesignActions;
const openMenu = vi.fn();
const edit = vi.fn();
/** Press a key the way the canvas hears it; whether it was one of ours. */
const press = (key: string, more: Partial<KeyPress> = {}, rightToLeft = false) => {
  const event = { key, shiftKey: false, altKey: false, ctrlKey: false, metaKey: false, ...more };
  return historyKey(event, actions) || canvasArrow(event, actions, rightToLeft) || partKey(event, actions, { rightToLeft, openMenu, edit });
};
const said = () => actions.get().said.text;
const list = (parent: string | null, slot = 0) => [...(siblingsAt(store.doc, parent, slot) ?? [])];
const open = (value: DesignedComposition = BAKERY, options = {}) => {
  store = new DesignStore(value, { followed: null, ...options });
  actions = new DesignActions(store, t);
};

beforeEach(() => {
  window.localStorage.clear();
  vi.clearAllMocks();
  open();
});

describe("keys", () => {
  it("walk along the page, into parts and out, the way the page is written", () => {
    expect(press("ArrowUp")).toBe(true);
    expect(store.get().head).toBe("last");
    expect(press("ArrowDown")).toBe(true);
    expect(store.get().head).toBe("last");
    press("Home");
    press("ArrowLeft", {}, true);
    expect(store.get().head).toBe("h1");
    press("ArrowRight", {}, true);
    expect(store.get().head).toBe("hero");
    press("ArrowRight");
    press("ArrowUp");
    expect(store.get().head).toBe("hero");
    store.select([]);
    press("ArrowLeft");
    expect(store.get().head).toBeNull();
    press("ArrowRight");
    expect(store.get().head).toBe("hero");
    expect(press("PageDown")).toBe(false);
    expect(press("x")).toBe(false);
    expect(press("x", { ctrlKey: true })).toBe(false);
    expect(press("z", { ctrlKey: true, altKey: true })).toBe(false);
    expect(press("x", { altKey: true })).toBe(false);
    expect(press("F10")).toBe(false);
    expect(press("F10", { shiftKey: true })).toBe(true);
    expect(press("ContextMenu")).toBe(true);
    expect(openMenu).toHaveBeenCalledTimes(2);
    press("Enter");
    expect(edit).toHaveBeenCalledOnce();
  });

  it("nudge parts among their neighbours, into a box and out", () => {
    store.select(["last"]);
    press("ArrowUp", { altKey: true });
    expect(list(null)).toEqual(["hero", "cols", "tabs", "last", "pic"]);
    press("ArrowRight", { altKey: true });
    expect(list("tabs", 1)).toEqual(["tp2", "last"]);
    press("ArrowLeft", { altKey: true });
    expect(list(null)).toEqual(["hero", "cols", "tabs", "last", "pic"]);
    press("ArrowLeft", { altKey: true }, true);
    expect(list("tabs", 1)).toEqual(["tp2", "last"]);
    press("ArrowRight", { altKey: true }, true);
    press("ArrowDown", { altKey: true });
    press("ArrowDown", { altKey: true });
    expect(said()).toBe("There is no place in that direction");
    press("ArrowLeft", { altKey: true });
    expect(said()).toBe("There is no place in that direction");
    store.select([]);
    press("ArrowUp", { altKey: true });
    expect(said()).toBe("There is no place in that direction");
    for (let times = 0; times < 6; times += 1) {
      press("z", { metaKey: true });
    }
    expect(list(null)).toEqual(["hero", "cols", "tabs", "pic", "last"]);
    press("y", { ctrlKey: true });
    expect(said()).toBe("Done again: move");
  });

  it("while moving: every place, and every key belongs to the move", () => {
    store.select(["pic"]);
    press("m");
    const places: string[] = [];
    press("Home");
    do {
      places.push(said());
      press("ArrowDown");
    } while (!said().startsWith("No further"));
    expect(places[0]).toBe("first in Page, 1 of 5");
    expect(places).toContain("first in Columns, column 2, 1 of 2");
    expect(places.at(-1)).toBe("after Paragraph, in Page, 5 of 5");
    expect(new Set(places).size).toBe(places.length);
    press("ArrowLeft");
    expect(said()).toMatch(/^No further/);
    press("Home");
    press("ArrowLeft", {}, true);
    expect(said()).toBe("first in Opening, 1 of 4");
    press("ArrowRight", {}, true);
    expect(said()).toBe("after Opening, in Page, 2 of 5");
    press("ArrowRight");
    press("End");
    press("ArrowUp");
    // Letters do nothing now, and deleting neither.
    expect(press("Delete")).toBe(false);
    press(" ");
    expect(said()).toBe("Picture stays where it is");
    press("m");
    press("Escape");
    expect(said()).toBe("Picture is back where it was");
    expect(store.undos).toHaveLength(0);
    // Without a move there is nothing to step, put down or cancel.
    const before = actions.get().said.count;
    actions.stepMoving("next");
    actions.putDown();
    actions.cancelMoving();
    store.select([]);
    press("m");
    expect(actions.get().said.count).toBe(before);
  });

  it("adds into a selected box that is empty, and after one that is not", () => {
    store.select(["last"]);
    actions.add({ kind: "box", id: "fresh", parts: [] });
    actions.add({ kind: "spacer", id: "one" });
    expect(list("fresh")).toEqual(["one"]);
    store.select(["fresh"]);
    actions.add({ kind: "columns", id: "both", columns: [{ parts: [] }, { parts: [] }] });
    expect(list("fresh")).toEqual(["one"]);
    actions.add({ kind: "spacer", id: "two" });
    expect(store.doc.nodes.get("both")?.slots).toEqual([["two"], []]);
  });

  it("copy, remove and go up one level at a time", () => {
    store.select(["h1", "b1"], "h1");
    press("d", { ctrlKey: true });
    expect(said()).toBe("2 parts duplicated");
    expect(list("hero")).toHaveLength(5);
    press("Backspace");
    expect(said()).toMatch(/^2 parts removed\. Now on Button/);
    store.edit("h1");
    press("Escape");
    expect(store.get()).toMatchObject({ editing: null, head: "h1" });
    press("Escape");
    expect(store.get().head).toBe("hero");
    press("Escape");
    press("Escape");
    expect(said()).toBe("The page");
    const before = actions.get().said.count;
    press("Delete");
    press("d", { metaKey: true });
    expect(actions.get().said.count).toBe(before);
    store.select(["hero", "cols", "tabs", "pic", "last"]);
    press("Delete");
    expect(said()).toBe("5 parts removed");
  });

  it("makes the selection longer and shorter among neighbours only", () => {
    press("ArrowDown", { shiftKey: true });
    expect(store.get().selected).toEqual([]);
    store.select(["b1"]);
    press("ArrowDown", { shiftKey: true });
    expect(store.get().selected).toEqual(["b1"]);
    press("ArrowUp", { shiftKey: true });
    press("ArrowUp", { shiftKey: true });
    expect(store.get()).toMatchObject({ selected: ["h1", "p1", "b1"], head: "h1" });
    press("ArrowDown", { shiftKey: true });
    expect(store.get()).toMatchObject({ selected: ["p1", "b1"], head: "p1" });
  });

  it("single letters are commands unless they are turned off, here and next time", () => {
    const focus = vi.fn();
    actions.onFocus("width", focus);
    store.select(["h1"]);
    expect(press("w")).toBe(true);
    expect(focus).toHaveBeenCalledOnce();
    actions.setLetters(false);
    expect(press("w")).toBe(false);
    expect(new DesignActions(store, t).get().letters).toBe(false);
    const storage = vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => { throw new Error("off"); });
    const kept = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("off"); });
    const other = new DesignActions(store, t);
    expect(other.get().letters).toBe(true);
    other.setLetters(false);
    expect(other.get().letters).toBe(false);
    storage.mockRestore();
    kept.mockRestore();
  });
});

describe("actions", () => {
  it("a part and one inside it are never selected together", () => {
    actions.toggle("h1");
    actions.toggle("hero");
    expect(store.get().selected).toEqual(["hero"]);
    actions.toggle("p1");
    expect(store.get().selected).toEqual(["p1"]);
    actions.toggle("p1");
    expect(said()).toBe("Nothing selected");
    actions.choose(null);
    expect(said()).toBe("Nothing selected");
  });

  it("says why something is refused, and changes nothing", () => {
    const before = store.doc;
    expect(actions.move(["hero"], { parent: "hero", slot: 0, index: 0 })).toBe(false);
    expect(said()).toBe("A part cannot go inside itself.");
    expect(actions.move(["last"], { parent: "h1", slot: 0, index: 0 })).toBe(false);
    expect(said()).toBe("That part cannot hold other parts.");
    expect(actions.add({ kind: "paragraph", id: "h1", text: [] })).toBe(false);
    expect(said()).toBe("A part with that id is already on the page.");
    expect(actions.run({ do: "remove", ids: ["gone"] })).toBe(false);
    expect(said()).toBe("That part or place is no longer there.");
    expect(store.doc).toBe(before);
    actions.moveItem("tabs", 0, 0, "Bread");
    actions.moveItem("tabs", 0, 9, "Bread");
    actions.moveItem("h1", 0, 1, "Bread");
    actions.moveItem("gone", 0, 1, "Bread");
    actions.moveItem("cols", 0, 5, "Column");
    expect(store.doc).toBe(before);
  });

  it("adds where it was told to, once", () => {
    const paragraph = (id: string) => ({ kind: "paragraph" as const, id, text: [] });
    actions.addHere({ parent: "cols", slot: 1, index: 0 });
    expect(actions.get().addAt).not.toBeNull();
    actions.add(paragraph("n1"));
    expect(list("cols", 1)).toEqual(["n1", "right"]);
    actions.add(paragraph("n2"));
    expect(list("cols", 1)).toEqual(["n1", "n2", "right"]);
    store.select([]);
    actions.add(paragraph("n3"));
    expect(list(null).at(-1)).toBe("n3");
  });

  it("content only: no moving, no dialog, but words", () => {
    open(BAKERY, { contentOnly: true });
    store.select(["h1"]);
    press("m");
    expect(store.get().moving).toBeNull();
    expect(said()).toBe("You may change the content of this page, not its structure or its look.");
    actions.openMoveTo();
    expect(actions.get().movingTo).toBe(false);
    expect(actions.run({ do: "set_content", id: "h1", part: { kind: "heading", id: "h1", level: 2, text: [{ text: "New" }] } })).toBe(true);
  });

  it("menus and dialogs give the focus back", () => {
    const back = vi.fn();
    const canvas = vi.fn();
    const stop = actions.onFocus("canvas", canvas);
    actions.openMenu({ x: 1, y: 1 }, back);
    expect(actions.get().menu).toBeNull();
    actions.openMoveTo();
    expect(actions.get().movingTo).toBe(false);
    store.select(["h1"]);
    actions.openMoveTo();
    actions.closeMoveTo();
    expect(canvas).toHaveBeenCalledOnce();
    actions.openMenu({ x: 1, y: 1 }, back);
    actions.closeMenu(false);
    actions.closeMenu();
    expect(back).not.toHaveBeenCalled();
    actions.openMenu({ x: 1, y: 1 }, back);
    actions.closeMenu();
    expect(back).toHaveBeenCalledOnce();
    // Round the panels that are shown.
    const bar = vi.fn();
    actions.onFocus("bar", bar);
    actions.focusNext("bar", false);
    actions.focusNext("bar", true);
    actions.focusNext(null, false);
    expect([canvas.mock.calls.length, bar.mock.calls.length]).toEqual([3, 1]);
    stop();
    stop();
    actions.focus("canvas");
    expect(canvas).toHaveBeenCalledTimes(3);
  });
});
