import { afterEach, describe, expect, it } from "vitest";
import type { DesignedComposition, DesignedPart } from "../../types/design";
import { openDocument } from "../store/document";
import { boxOf, partsIn, Places, placesForMove, type Box } from "./geometry";

const paragraph = (id: string): DesignedPart => ({ kind: "paragraph", id, text: [] });
const value: DesignedComposition = {
  parts: [
    paragraph("a"),
    { kind: "box", id: "row", parts: [paragraph("b"), paragraph("c"), paragraph("d")] },
    { kind: "columns", id: "cols", columns: [{ parts: [paragraph("e")] }, { parts: [] }] },
  ],
};
/** Two beside one another in the row, a third below them; an empty second column. */
const BOXES: Record<string, Box> = {
  page: { left: 0, top: 0, right: 200, bottom: 300 },
  a: { left: 0, top: 0, right: 200, bottom: 50 },
  row: { left: 0, top: 60, right: 200, bottom: 160 },
  b: { left: 0, top: 60, right: 100, bottom: 110 },
  c: { left: 100, top: 60, right: 200, bottom: 110 },
  d: { left: 0, top: 110, right: 100, bottom: 160 },
  cols: { left: 0, top: 200, right: 200, bottom: 300 },
  first: { left: 0, top: 200, right: 100, bottom: 300 },
  e: { left: 0, top: 200, right: 100, bottom: 240 },
  second: { left: 100, top: 200, right: 200, bottom: 300 },
};

function page(dir = "ltr") {
  const element = (name: string, children: HTMLElement[] = [], part = true) => {
    const made = document.createElement("div");
    const box = BOXES[name];
    if (part) {
      made.dataset.part = name;
    }
    if (box !== undefined) {
      made.getBoundingClientRect = () => new DOMRect(box.left, box.top, box.right - box.left, box.bottom - box.top);
    }
    made.append(...children);
    return made;
  };
  const empty = element("second", [], false);
  empty.dataset.empty = "cols 1";
  const root = element("page", [element("a"), element("row", [element("b"), element("c"), element("d")]), element("cols", [element("first", [element("e")], false), element("holder", [empty], false)])], false);
  root.style.direction = dir;
  document.body.append(root);
  return root;
}
const doc = openDocument(value, null);
const at = (places: Places, x: number, y: number) => {
  const found = places.at({ x, y });
  return found === null ? null : [found.place.parent, found.place.slot, found.place.index];
};
const line = (box: Box | null | undefined) => (box === null || box === undefined ? null : [box.left, box.top, box.right, box.bottom]);

afterEach(() => {
  document.body.replaceChildren();
});

describe("Places", () => {
  it("finds the innermost list under the pointer, and the place in it", () => {
    const places = placesForMove(page(), doc, ["a"]);
    // Without "a", the row is first.
    expect(at(places, 50, 40)).toEqual([null, 0, 0]);
    expect(at(places, 50, 190)).toEqual([null, 0, 1]);
    expect(at(places, 10, 80)).toEqual(["row", 0, 0]);
    expect(at(places, 90, 80)).toEqual(["row", 0, 1]);
    expect(at(places, 190, 80)).toEqual(["row", 0, 2]);
    expect(at(places, 10, 130)).toEqual(["row", 0, 2]);
    expect(at(places, 90, 130)).toEqual(["row", 0, 3]);
    // At its very edge: beside the box, not in it.
    expect(at(places, 90, 157)).toEqual([null, 0, 1]);
    expect(at(places, 50, 280)).toEqual(["cols", 0, 1]);
    expect(at(places, 150, 280)).toEqual(["cols", 1, 0]);
  });

  it("draws the line between those beside one another, or below", () => {
    const places = placesForMove(page(), doc, ["a"]);
    const of = (parent: string | null, slot: number, index: number) => line(places.lineOf({ parent, slot, index }));
    expect(of("row", 0, 0)).toEqual([0, 60, 0, 110]);
    expect(of("row", 0, 1)).toEqual([100, 60, 100, 110]);
    // "c" and "d" are not on one line: after "c".
    expect(of("row", 0, 2)).toEqual([200, 60, 200, 110]);
    expect(of("row", 0, 3)).toEqual([100, 110, 100, 160]);
    expect(of(null, 0, 0)).toEqual([0, 60, 200, 60]);
    expect(of(null, 0, 1)).toEqual([0, 180, 200, 180]);
    expect(of(null, 0, 2)).toEqual([0, 300, 200, 300]);
    expect(of("cols", 1, 0)).toEqual([100, 250, 200, 250]);
    expect(of("a", 0, 0)).toBeNull();
  });

  it("from right to left the first is on the right", () => {
    const places = placesForMove(page("rtl"), doc, ["a"]);
    expect(at(places, 190, 80)).toEqual(["row", 0, 0]);
    expect(at(places, 10, 80)).toEqual(["row", 0, 2]);
    expect(line(places.lineOf({ parent: "row", slot: 0, index: 0 }))).toEqual([100, 60, 100, 110]);
  });

  it("offers nothing inside what is dragged, or too deep", () => {
    const root = page();
    expect(at(placesForMove(root, doc, ["row"]), 10, 80)).toEqual([null, 0, 1]);
    expect(at(new Places(root, doc, [], 8, 8), 10, 80)).toEqual([null, 0, 1]);
    expect(new Places(root, doc, [], 1, 5000).at({ x: 10, y: 80 })).toBeNull();
  });
});

it("a rectangle takes what it touches, and a holder only when all of it is inside", () => {
  const root = page();
  const box = (left: number, top: number, right: number, bottom: number) => partsIn(root, doc, { left, top, right, bottom });
  expect(box(10, 10, 120, 70)).toEqual(["a", "b", "c"]);
  expect(box(0, 55, 200, 170)).toEqual(["row"]);
  expect(box(150, 170, 190, 190)).toEqual([]);
});

it("an element without a box of its own is as large as what is in it", () => {
  const root = page();
  const range = { selectNodeContents: () => undefined, getBoundingClientRect: () => new DOMRect(1, 2, 3, 4) };
  document.createRange = () => range as unknown as Range;
  const holder = document.createElement("div");
  holder.append(document.createElement("b"));
  root.append(holder);
  expect(boxOf(holder)).toEqual({ left: 1, top: 2, right: 4, bottom: 6 });
});
