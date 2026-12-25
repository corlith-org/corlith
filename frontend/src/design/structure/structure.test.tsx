import { act, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ENGLISH } from "../../test/messages";
import { BAKERY } from "../../test/design";
import { DesignStoreProvider } from "../store/hooks";
import { DesignStore } from "../store/store";
import { DesignActions, DesignActionsProvider } from "../move/actions";
import { DropTargets } from "../move/drag";
import { HiddenParts, HiddenProvider } from "./hidden";
import { StructureList } from "./StructureList";

let store: DesignStore;
let actions: DesignActions;
let hidden: HiddenParts;
const ROW = 32;

function list(rightToLeft = false, contentOnly = false) {
  store = new DesignStore(BAKERY, { followed: null, contentOnly });
  actions = new DesignActions(store, (id, args) => ENGLISH.format(id, args));
  const targets = new DropTargets();
  const frame = document.createElement("iframe");
  document.body.append(frame);
  targets.set({ frame, scale: () => 1, measure: () => { throw new Error("not over the canvas"); }, show: () => undefined, scroll: () => undefined });
  hidden = new HiddenParts();
  const List = () => {
    const [renaming, setRenaming] = useState<string | null>(null);
    return <StructureList rightToLeft={rightToLeft} targets={targets} renaming={renaming} onRename={setRenaming} />;
  };
  render(
    <DesignStoreProvider value={store}>
      <DesignActionsProvider value={actions}>
        <HiddenProvider value={hidden}>
          <List />
        </HiddenProvider>
      </DesignActionsProvider>
    </DesignStoreProvider>,
  );
  const tree = screen.getByRole("tree");
  tree.getBoundingClientRect = () => new DOMRect(0, 0, 200, 600);
  // All of it is in sight: nothing scrolls.
  Object.defineProperties(tree, { clientHeight: { value: 600 }, scrollTop: { configurable: true, get: () => 0, set: () => undefined } });
  return tree;
}
const row = (id: string) => document.getElementById(`design-row-${id}`)!;
/** A press, as a browser tells it: the click comes last. */
const press = (element: Element) => {
  fireEvent.pointerDown(element, { pointerId: 1, button: 0 });
  fireEvent.pointerUp(element, { pointerId: 1, button: 0 });
  fireEvent.click(element);
};
const order = () => screen.getAllByRole("treeitem").map((element) => element.id.replace("design-row-", ""));
const nextFrame = () => act(async () => { await new Promise((done) => requestAnimationFrame(done)); });
/** Drag row `id` to `rows` rows from the top (a fraction is how far into that row). */
async function drag(id: string, rows: number, { drop = true, pointerType = "mouse" } = {}) {
  const at = { pointerId: 1, button: 0, pointerType, clientX: 10 };
  fireEvent.pointerDown(row(id), { ...at, clientY: 0 });
  fireEvent.pointerMove(row(id), { ...at, clientY: 20 });
  fireEvent.pointerMove(row(id), { ...at, clientY: rows * ROW });
  await nextFrame();
  if (drop) {
    fireEvent.pointerUp(row(id), { ...at, clientY: rows * ROW });
  }
}

beforeEach(() => {
  document.body.replaceChildren();
  Element.prototype.setPointerCapture = () => undefined;
});

describe("StructureList", () => {
  it("dragged rows go beside a row or into one that holds parts; the mark shows where", async () => {
    list();
    // hero h1 p1 b1 cols left right tabs tp1 tp2 pic last
    await drag("last", 1.2, { drop: false });
    const mark = document.querySelector<HTMLElement>(".design-tree__mark")!;
    expect([mark.hidden, mark.style.top]).toEqual([false, `${ROW}px`]);
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(mark.hidden).toBe(true);
    expect(order().at(-1)).toBe("last");
    await drag("last", 1.2);
    expect(order().slice(0, 3)).toEqual(["hero", "last", "h1"]);
    // The click after it chooses nothing.
    fireEvent.click(row("last"));
    await drag("last", 5.5);
    expect(order().slice(4, 7)).toEqual(["cols", "last", "left"]);
    // Not beside itself, and not into itself.
    await drag("last", 5.5);
    await drag("hero", 1.5);
    expect(order().slice(0, 5)).toEqual(["hero", "h1", "p1", "b1", "cols"]);
    // Into a closed box: at its end.
    press(row("hero"));
    fireEvent.keyDown(screen.getByRole("tree"), { key: "ArrowLeft" });
    await drag("pic", 0.5);
    expect(store.doc.nodes.get("pic")?.parent).toBe("hero");
    // A finger scrolls the list.
    const before = store.doc;
    await drag("cols", 0.1, { pointerType: "touch" });
    expect(store.doc).toBe(before);
  });

  it("closing what holds the selected part selects the holder, and a click opens and closes", () => {
    const tree = list();
    press(row("h1"));
    press(row("hero").querySelector(".design-tree__fold")!);
    expect(store.get().head).toBe("hero");
    expect(order()[1]).toBe("cols");
    press(row("hero").querySelector(".design-tree__fold")!);
    expect(order()[1]).toBe("h1");
    // Selecting something inside a closed one opens it.
    press(row("hero").querySelector(".design-tree__fold")!);
    act(() => { store.select(["p1"]); });
    expect(order()[1]).toBe("h1");
    // And it closes again with the selection elsewhere, until it is opened.
    act(() => { store.select(["cols"]); });
    expect(order()[1]).toBe("cols");
    press(row("hero").querySelector(".design-tree__fold")!);
    act(() => { store.select([]); });
    fireEvent.contextMenu(row("cols"));
    expect(actions.get().menu).not.toBeNull();
    expect(store.get().head).toBe("cols");
    fireEvent.contextMenu(row("cols"));
    fireEvent.keyDown(tree, { key: "ArrowUp" });
    fireEvent.keyDown(tree, { key: "ArrowUp", shiftKey: true });
    expect(store.get().selected).toEqual(["p1", "b1"]);
    expect(fireEvent.keyDown(tree, { key: "q" })).toBe(true);
    const canvas = vi.fn();
    actions.onFocus("canvas", canvas);
    fireEvent.keyDown(tree, { key: "Enter" });
    expect(canvas).toHaveBeenCalledOnce();
    expect(store.get().editing).toBe("p1");
  });

  it("the arrows go the way the editor is written", () => {
    const tree = list(true);
    fireEvent.keyDown(tree, { key: "ArrowRight" });
    expect(row("hero")).toHaveAttribute("aria-expanded", "false");
    fireEvent.keyDown(tree, { key: "ArrowLeft" });
    fireEvent.keyDown(tree, { key: "ArrowLeft" });
    expect(store.get().head).toBe("h1");
    fireEvent.keyDown(tree, { key: "ArrowUp" });
    fireEvent.keyDown(tree, { key: "ArrowUp" });
    expect(store.get().head).toBe("hero");
  });

  it("nothing is dragged without the right to design", async () => {
    list(false, true);
    await drag("last", 1.2);
    expect(order().at(-1)).toBe("last");
  });

  it("gives a part a name with F2, and Escape or no change keeps the old one", () => {
    const tree = list();
    press(row("cols"));
    fireEvent.keyDown(tree, { key: "F2" });
    const field = screen.getByRole("textbox", { name: "Name of Columns" });
    expect(field).toHaveFocus();
    // Its keys are its own.
    fireEvent.keyDown(field, { key: "Delete" });
    fireEvent.change(field, { target: { value: " Hours " } });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(store.doc.entries.get("cols")?.name).toBe("Hours");
    expect(actions.get().said.text).toBe("The part is now called Hours");
    expect(tree).toHaveFocus();
    fireEvent.doubleClick(row("cols"));
    fireEvent.change(screen.getByRole("textbox", { name: "Name of Hours" }), { target: { value: "No" } });
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Name of Hours" }), { key: "Escape" });
    expect(store.doc.entries.get("cols")?.name).toBe("Hours");
    fireEvent.keyDown(tree, { key: "F2" });
    fireEvent.change(screen.getByRole("textbox", { name: "Name of Hours" }), { target: { value: "" } });
    fireEvent.blur(screen.getByRole("textbox", { name: "Name of Hours" }));
    expect(store.doc.entries.get("cols")).toBeUndefined();
  });

  it("H and the eye hide a part while editing, which changes nothing of the page", () => {
    const tree = list();
    press(row("pic"));
    fireEvent.keyDown(tree, { key: "h" });
    expect([...hidden.get()]).toEqual(["pic"]);
    expect(row("pic")).toHaveTextContent("hidden while editing");
    expect(actions.get().said.text).toContain("Visitors still see it");
    press(row("cols").querySelector(".design-tree__eye")!);
    expect([...hidden.get()]).toEqual(["pic", "cols"]);
    fireEvent.keyDown(tree, { key: "h" });
    expect([...hidden.get()]).toEqual(["cols"]);
    act(() => { hidden.showAll(); });
    expect(hidden.get().size).toBe(0);
    expect(store.value()).toEqual(BAKERY);
    expect(store.undos).toHaveLength(0);
  });

  it("finds parts by name, kind and words, with what holds them", () => {
    const tree = list();
    const find = screen.getByRole("searchbox", { name: "Find in the structure" });
    fireEvent.change(find, { target: { value: "apple" } });
    expect(order()).toEqual(["tabs", "tp2"]);
    expect(screen.getByText("1 part found")).toBeInTheDocument();
    fireEvent.keyDown(find, { key: "Enter" });
    expect(store.get().head).toBe("tp2");
    expect(tree).toHaveFocus();
    fireEvent.change(find, { target: { value: "nowhere to be seen" } });
    expect(screen.queryAllByRole("treeitem")).toEqual([]);
    expect(screen.getByText("Nothing on the page has these words")).toBeInTheDocument();
    fireEvent.keyDown(find, { key: "Escape" });
    expect(order()).toHaveLength(12);
  });

  it("in what was found Enter and the arrow go to the first; an input method's Enter does not", () => {
    const tree = list();
    const find = screen.getByRole("searchbox", { name: "Find in the structure" });
    fireEvent.change(find, { target: { value: "apple" } });
    fireEvent.keyDown(find, { key: "Enter", isComposing: true });
    expect(store.get().head).toBeNull();
    fireEvent.change(find, { target: { value: "" } });
    fireEvent.keyDown(find, { key: "ArrowDown" });
    expect(store.get().head).toBeNull();
    expect(tree).toHaveFocus();
  });

  it("a name is not for someone who changes only the content", () => {
    const tree = list(false, true);
    press(row("cols"));
    fireEvent.keyDown(tree, { key: "F2" });
    expect(screen.queryByRole("textbox", { name: "Name of Columns" })).toBeNull();
    expect(actions.get().said.text).toBe("You may change the content of this page, not its structure or its look.");
  });

  it("Home, End, Space, and the arrows in and out of what holds parts", () => {
    const tree = list();
    fireEvent.keyDown(tree, { key: "End" });
    expect(store.get().head).toBe("last");
    // Nothing comes after it, and nothing holds it.
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    fireEvent.keyDown(tree, { key: "ArrowRight" });
    fireEvent.keyDown(tree, { key: "ArrowLeft" });
    expect(store.get().head).toBe("last");
    fireEvent.keyDown(tree, { key: "Home" });
    fireEvent.keyDown(tree, { key: "ArrowRight" });
    expect(store.get().head).toBe("h1");
    fireEvent.keyDown(tree, { key: "ArrowLeft" });
    expect(store.get().head).toBe("hero");
    fireEvent.keyDown(tree, { key: "ArrowLeft" });
    expect(row("hero")).toHaveAttribute("aria-expanded", "false");
    fireEvent.keyDown(tree, { key: "ArrowRight" });
    expect(row("hero")).toHaveAttribute("aria-expanded", "true");
    // Space takes it out of the selection, and the keys go on from there.
    fireEvent.keyDown(tree, { key: " " });
    expect(store.get().selected).toEqual([]);
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    expect(store.get().head).toBe("h1");
    fireEvent.keyDown(tree, { key: "F10", shiftKey: true });
    expect(actions.get().menu).not.toBeNull();
  });

  it("clicks with Shift or Ctrl select several; one that is not selected is named on its own", () => {
    list();
    press(row("pic"));
    fireEvent.pointerDown(row("last"), { pointerId: 1, button: 0 });
    fireEvent.pointerUp(row("last"), { pointerId: 1, button: 0 });
    fireEvent.click(row("last"), { ctrlKey: true });
    expect(store.get().selected).toEqual(["pic", "last"]);
    fireEvent.doubleClick(row("cols"));
    expect(store.get().selected).toEqual(["cols"]);
    const field = screen.getByRole("textbox", { name: "Name of Columns" });
    // In the field a click is the field's.
    fireEvent.doubleClick(row("cols"));
    fireEvent.pointerDown(field, { pointerId: 1, button: 0 });
    fireEvent.click(field);
    expect(field).toBeInTheDocument();
  });

  it("a long list draws the rows in sight, and scrolls while a row is dragged to its edge", async () => {
    const tree = list();
    const many = Array.from({ length: 200 }, (_, index) => ({ kind: "spacer" as const, id: `s${index}` }));
    act(() => { store.run({ do: "insert", place: { parent: null, slot: 0, index: 0 }, parts: many, design: {} }, { select: [] }); });
    expect(order().length).toBeLessThan(60);
    let top = 0;
    Object.defineProperty(tree, "scrollTop", { configurable: true, get: () => top, set: (to: number) => { top = to; } });
    fireEvent.keyDown(tree, { key: "End" });
    expect(top).toBeGreaterThan(5000);
    fireEvent.scroll(tree);
    expect(order()).toContain("last");
    fireEvent.keyDown(tree, { key: "Home" });
    expect(top).toBe(0);
    fireEvent.scroll(tree);
    const at = { pointerId: 1, button: 0, pointerType: "mouse", clientX: 10 };
    for (const [y, by] of [[590, 8], [5, -8], [300, 0]] as const) {
      top = 100;
      fireEvent.pointerDown(row("s0"), { ...at, clientY: 0 });
      fireEvent.pointerMove(row("s0"), { ...at, clientY: 20 });
      await nextFrame();
      top = 100;
      fireEvent.pointerMove(row("s0"), { ...at, clientY: y });
      await nextFrame();
      expect(top).toBe(100 + by);
      fireEvent.keyDown(document.body, { key: "Escape" });
    }
  });

  it("closes and opens everything at once", () => {
    list();
    press(row("h1"));
    fireEvent.click(screen.getByRole("button", { name: "Close all" }));
    expect(order()).toEqual(["hero", "cols", "tabs", "pic", "last"]);
    expect(store.get().head).toBe("hero");
    fireEvent.click(screen.getByRole("button", { name: "Open all" }));
    expect(order()).toHaveLength(12);
  });

  it("tells what a part has that is not seen", () => {
    list();
    act(() => { store.run({ do: "set_part", id: "pic", values: { hide_on: ["phone"], conditions: { signed_in: true }, motion: { name: "rise", when: "seen" } } }); });
    act(() => { store.run({ do: "set_style", target: { part: "last", area: "self" }, values: { position: "absolute" } }); });
    act(() => { store.run({ do: "set_style", target: { part: "h1", area: "self", device: "phone" }, values: { stack: 2 } }); });
    act(() => { store.run({ do: "set_style", target: { part: "p1", area: "self" }, values: { position: "relative" } }); });
    expect(row("last")).toHaveTextContent("Placed freely");
    expect(row("h1")).toHaveTextContent("Placed freely");
    expect(row("p1")).not.toHaveTextContent("Placed freely");
    expect(row("pic")).toHaveTextContent("Shown only to some visitors");
    expect(row("pic")).toHaveTextContent("Hidden on some screens");
    expect(row("pic")).toHaveTextContent("Moves when it appears");
  });
});
