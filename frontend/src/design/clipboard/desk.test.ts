import { beforeEach, describe, expect, it, vi } from "vitest";
import { BAKERY, designProps } from "../../test/design";
import type { Translate } from "../../hooks/useMessages";
import { ENGLISH } from "../../test/messages";
import type { OwnDesign } from "../../types/design";
import { DesignActions } from "../move/actions";
import { DesignStore } from "../store/store";
import { ClipboardDesk } from "./desk";
import { MOST_PASTED } from "./limits";

const t: Translate = (id, args) => ENGLISH.format(id, args);
const HERO = (BAKERY.design as OwnDesign).parts?.hero ?? {};
let store: DesignStore;
let actions: DesignActions;
let keeps = false;
function desk(contentOnly = false, origin = "https://bakery.example") {
  store = new DesignStore(BAKERY, { followed: null, contentOnly });
  actions = new DesignActions(store, t);
  const { text, offered, site_styles, may } = designProps();
  return new ClipboardDesk(actions, t, { text, offered, site_styles, may, origin, keeps: () => keeps });
}
const said = () => actions.get().said.text;
const HTML = "<h2>New <b>bread</b></h2><p>Come in.</p>";
beforeEach(() => {
  keeps = false;
  vi.unstubAllGlobals();
});

describe("ClipboardDesk", () => {
  it("copies parts with their looks and pastes them after the selected one, as one step", () => {
    const it_ = desk();
    store.select(["hero"]);
    const text = it_.copied() ?? "";
    store.select(["cols"]);
    expect(it_.paste({ text, html: "<p>not this</p>" })).toBe(true);
    const copy = store.get().head ?? "";
    expect(store.doc.top.indexOf(copy)).toBe(2);
    expect(store.doc.entries.get(copy)).toEqual(HERO);
    expect(said()).toBe("Opening pasted after Columns, in Page, 3 of 6");
    expect(it_.get()).toBeNull();
    store.undo();
    expect(store.value()).toEqual(BAKERY);
  });

  it("with nothing selected copies the page; cutting takes the parts away and they can be put back", () => {
    const it_ = desk();
    expect(JSON.parse(it_.copied() ?? "")).toMatchObject({ corlith: "parts", version: 1, parts: [{ id: "hero" }, { id: "cols" }, { id: "tabs" }, { id: "pic" }, { id: "last" }] });
    store.select(["last", "pic"]);
    const text = it_.copied() ?? "";
    it_.finishCut();
    expect(said()).toBe("2 parts cut");
    expect(store.doc.top).toEqual(["hero", "cols", "tabs"]);
    it_.paste({ text, html: "" });
    expect(store.doc.top).toHaveLength(5);
  });

  it("other text comes plain, with the offer to keep its formatting, and back again", () => {
    const it_ = desk();
    store.select(["last"]);
    it_.paste({ text: "New bread\nCome in.", html: HTML });
    const kinds = () => store.doc.top.slice(5).map((id) => store.doc.nodes.get(id)?.part.kind);
    expect(kinds()).toEqual(["paragraph", "paragraph"]);
    expect(it_.get()).toMatchObject({ other: "formatted" });
    expect(said()).toContain("pasted as plain text");
    it_.change();
    expect(kinds()).toEqual(["heading", "paragraph"]);
    expect(it_.get()?.other).toBe("plain");
    it_.change();
    expect(kinds()).toEqual(["paragraph", "paragraph"]);
    // After another change it is too late: that change would be lost.
    store.run({ do: "remove", ids: ["hero"] });
    expect(it_.canChange).toBe(false);
    it_.change();
    expect(store.doc.nodes.has("hero")).toBe(false);
    keeps = true;
    it_.paste({ text: "", html: HTML });
    expect(store.doc.nodes.get(store.get().selected[0] ?? "")?.part.kind).toBe("heading");
  });

  it("says and shows what was left out", () => {
    const it_ = desk();
    it_.paste({ text: "a", html: "<p>a</p><script>1</script><img src=x>" });
    expect(said()).toMatch(/pasted .*Left out: 1 script or style, 1 picture/);
    expect(it_.get()?.left).toHaveLength(2);
    it_.dismiss();
    expect(it_.get()).toBeNull();
    expect(it_.paste({ text: "", html: "<script>1</script>" })).toBe(false);
    expect(said()).toContain("Nothing of this can be put on the page.");
    it_.paste({ text: "", html: "" });
    expect(said()).toBe("There is nothing to paste.");
    it_.paste({ text: "x".repeat(MOST_PASTED + 1), html: "" });
    expect(said()).toContain("too much");
    it_.paste({ text: '{"corlith":"parts","version":3,"parts":[]}', html: "" });
    expect(said()).toContain("newer Corlith");
  });

  it("goes into the selected box when it is empty", () => {
    const it_ = desk();
    store.run({ do: "insert", place: { parent: null, slot: 0, index: 0 }, parts: [{ kind: "box", id: "empty", parts: [] }], design: {} });
    it_.paste({ text: "inside", html: "" });
    expect(store.doc.nodes.get("empty")?.slots[0]).toHaveLength(1);
  });

  it("copies a look, gives it to others as far as it fits, and takes looks away", () => {
    const it_ = desk();
    store.select(["hero"]);
    const look = it_.copiedLook() ?? "";
    store.select(["cols", "last"]);
    it_.paste({ text: look, html: "" });
    expect(store.doc.entries.get("cols")?.styles).toEqual(HERO.styles);
    expect(store.doc.entries.get("cols")?.name).toBeUndefined();
    expect(store.undos).toHaveLength(1);
    store.select(["hero"]);
    it_.resetLook();
    expect(store.doc.entries.get("hero")).toEqual({ name: "Opening", element: "section" });
    it_.resetLook();
    expect(said()).toBe("It has no look of its own.");
    store.select([]);
    it_.paste({ text: look, html: "" });
    expect(said()).toContain("Select the part");
  });

  it("“Add here” says where a paste goes, once", () => {
    const it_ = desk();
    actions.addHere({ parent: "hero", slot: 0, index: 1 });
    expect(it_.paste({ text: "here", html: "" })).toBe(true);
    expect(store.doc.nodes.get("hero")?.slots[0]?.[1]).toBe(store.get().head);
    expect(actions.get().addAt).toBeNull();
  });

  it("more than a page can hold is refused whole, and shown", () => {
    const it_ = desk();
    const parts = Array.from({ length: 1000 }, (_, index) => ({ kind: "spacer", id: `s${index}` }));
    expect(it_.paste({ text: JSON.stringify({ corlith: "parts", version: 1, site: "https://bakery.example", parts }), html: "" })).toBe(false);
    expect(store.value()).toEqual(BAKERY);
    expect(it_.get()).toEqual({ said: said(), left: [], other: null });
    expect(said()).not.toBe("");
  });

  it("from another site: what only that one has leaves a box named for it", () => {
    const it_ = desk();
    store.select(["pic"]);
    const text = (it_.copied() ?? "").replace("https://bakery.example", "https://other.example");
    it_.paste({ text, html: "" });
    const made = store.get().head ?? "";
    expect(store.doc.nodes.get(made)?.part.kind).toBe("box");
    expect(store.doc.entries.get(made)?.name).toBe("Place for Picture: A loaf");
    it_.paste({ text: JSON.stringify({ corlith: "parts", version: 1, site: "https://other.example", parts: [{ kind: "listing", id: "l", listing: "news" }] }), html: "" });
    expect(store.doc.entries.get(store.get().head ?? "")?.name).toMatch(/^Place for [^:]+$/);
  });

  it("a kind the page is not offered stays as its words", () => {
    store = new DesignStore(BAKERY, { followed: null });
    actions = new DesignActions(store, t);
    const { text, site_styles, may } = designProps();
    const it_ = new ClipboardDesk(actions, t, { text, offered: [{ kind: "paragraph" }], site_styles, may, origin: "https://bakery.example", keeps: () => true });
    it_.paste({ text: "", html: HTML });
    expect(store.get().selected.map((id) => store.doc.nodes.get(id)?.part)).toMatchObject([{ kind: "paragraph", text: [{ text: "New bread" }] }, { kind: "paragraph" }]);
  });

  it("a shared style is copied with the look, and taken away with it", () => {
    const it_ = desk();
    store.run({ do: "set_part", id: "pic", values: { shared: ["card"] } });
    store.select(["pic"]);
    expect(JSON.parse(it_.copiedLook() ?? "")).toMatchObject({ corlith: "look", look: { shared: ["card"] } });
    it_.resetLook();
    expect(store.doc.entries.get("pic")).toBeUndefined();
    // One without a look gives none: the other loses its own.
    const none = it_.copiedLook() ?? "";
    store.select(["hero"]);
    it_.paste({ text: none, html: "" });
    expect(store.doc.entries.get("hero")?.styles).toBeUndefined();
    store.select([]);
    expect(it_.copiedLook()).toBeNull();
  });

  it("looks of every state and device are taken over exactly", () => {
    const it_ = desk();
    const at = { part: "pic", area: "self" };
    store.run({ do: "set_style", target: { ...at, state: "hover" }, values: { opacity: 500 } });
    store.run({ do: "set_style", target: { ...at, state: "hover", device: "phone" }, values: { opacity: 400 } });
    store.select(["pic"]);
    const look = it_.copiedLook() ?? "";
    store.select(["hero"]);
    it_.paste({ text: look, html: "" });
    expect(store.doc.entries.get("hero")?.styles).toEqual(store.doc.entries.get("pic")?.styles);
  });

  it("someone who may change only the content gives and takes no looks", () => {
    const it_ = desk(true);
    store.select(["hero"]);
    const look = it_.copiedLook() ?? "";
    store.select(["cols"]);
    expect(it_.paste({ text: look, html: "" })).toBe(false);
    store.select(["hero"]);
    it_.resetLook();
    it_.finishCut();
    expect(store.value()).toEqual(BAKERY);
    expect(said()).toContain("not its structure");
  });

  it("copies a look from the menu, or names the keys; without a part there is nothing to copy", async () => {
    const it_ = desk();
    const writeText = vi.fn(() => Promise.resolve());
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    await it_.copyLook();
    expect(writeText).not.toHaveBeenCalled();
    store.select(["hero"]);
    await it_.copyLook();
    expect(said()).toBe("Look of Opening copied");
    await it_.copy({ cut: true });
    expect(said()).toBe("Opening cut");
    store.undo();
    store.select(["hero"]);
    vi.stubGlobal("navigator", { clipboard: { writeText: () => Promise.reject(new Error("refused")) } });
    Object.assign(document, { execCommand: () => false });
    await it_.copyLook();
    expect(said()).toContain("Press Ctrl or ⌘ and C");
    // The older way: the browser's own copy command.
    let kept = "";
    Object.assign(document, { execCommand: () => document.dispatchEvent(Object.assign(new Event("copy", { cancelable: true }), { clipboardData: { setData: (_type: string, text: string) => { kept = text; } } })) });
    await it_.copyLook();
    expect(JSON.parse(kept)).toMatchObject({ corlith: "look" });
    store.run({ do: "remove", ids: [...store.doc.top] });
    kept = "";
    await it_.copy();
    expect(kept).toBe("");
  });

  it("someone who may change only the content pastes no parts", () => {
    const it_ = desk(true);
    expect(it_.paste({ text: "a", html: "" })).toBe(false);
    expect(said()).toContain("not its structure");
    expect(store.value()).toEqual(BAKERY);
  });

  it("from the menu: the browser's clipboard, the older way, or the keys to press", async () => {
    const it_ = desk();
    store.select(["last"]);
    const writeText = vi.fn(() => Promise.resolve());
    vi.stubGlobal("navigator", { clipboard: { writeText, read: () => Promise.reject(new Error("refused")) } });
    await it_.copy();
    expect(writeText).toHaveBeenCalledOnce();
    expect(said()).toBe("Paragraph copied");
    await it_.pasteFromMenu();
    expect(said()).toContain("Press Ctrl or ⌘ and V");
    vi.stubGlobal("navigator", {});
    Object.assign(document, { execCommand: () => false });
    await it_.copy({ cut: true });
    expect(said()).toContain("Press Ctrl or ⌘ and C");
    expect(store.doc.nodes.has("last")).toBe(true);
    const item = { types: ["text/plain"], getType: () => Promise.resolve({ text: () => Promise.resolve("words") }) };
    vi.stubGlobal("navigator", { clipboard: { read: () => Promise.resolve([item]) } });
    await it_.pasteFromMenu();
    expect(store.doc.top).toHaveLength(6);
  });
});
