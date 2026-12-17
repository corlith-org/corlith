import { describe, expect, it } from "vitest";
import type { MenuLinkInput } from "../types/contract";
import { applyMove, availableMoves, countLinks, height, locate, nextLinkId, removeLink, updateLink, withPositions } from "./menu-tree";

function link(id: string, children: MenuLinkInput[] = []): MenuLinkInput {
  return { id, title: id, target: { kind: "path", path: `/${id}` }, position: 0, enabled: true, children };
}

function ids(tree: readonly MenuLinkInput[]): string[] {
  return tree.map((item) => (item.children.length === 0 ? item.id : `${item.id}[${ids(item.children).join(",")}]`));
}

const TREE = [link("a"), link("b", [link("b1"), link("b2")]), link("c")];

describe("locate, height and count", () => {
  it("finds links at any depth", () => {
    expect(locate(TREE, "b2")).toMatchObject({ parentId: "b", index: 1, depth: 2 });
    expect(locate(TREE, "c")).toMatchObject({ parentId: null, index: 2, depth: 1 });
    expect(locate(TREE, "missing")).toBeNull();
  });

  it("measures subtrees", () => {
    expect(height(link("x"))).toBe(1);
    expect(height(TREE[1] as MenuLinkInput)).toBe(2);
    expect(countLinks(TREE)).toBe(5);
  });
});

describe("availableMoves", () => {
  it("allows only possible moves", () => {
    expect(availableMoves(TREE, "a", 3)).toEqual({ up: false, down: true, indent: false, outdent: false });
    expect(availableMoves(TREE, "b", 3)).toEqual({ up: true, down: true, indent: true, outdent: false });
    expect(availableMoves(TREE, "b2", 3)).toEqual({ up: true, down: false, indent: true, outdent: true });
    expect(availableMoves(TREE, "c", 3)).toEqual({ up: true, down: false, indent: true, outdent: false });
    expect(availableMoves(TREE, "missing", 3)).toEqual({ up: false, down: false, indent: false, outdent: false });
  });

  it("refuses to indent past the deepest level, counting the links below", () => {
    expect(availableMoves(TREE, "b", 2).indent).toBe(false);
    expect(availableMoves(TREE, "c", 2).indent).toBe(true);
    expect(availableMoves(TREE, "b2", 2).indent).toBe(false);
    expect(availableMoves(TREE, "b2", 3).indent).toBe(true);
  });
});

describe("applyMove", () => {
  it("moves up and down among siblings", () => {
    expect(ids(applyMove(TREE, "b", "up", 3))).toEqual(["b[b1,b2]", "a", "c"]);
    expect(ids(applyMove(TREE, "b", "down", 3))).toEqual(["a", "c", "b[b1,b2]"]);
    expect(ids(applyMove(TREE, "b2", "up", 3))).toEqual(["a", "b[b2,b1]", "c"]);
  });

  it("indents under the previous sibling as its last child", () => {
    expect(ids(applyMove(TREE, "c", "indent", 3))).toEqual(["a", "b[b1,b2,c]"]);
    expect(ids(applyMove(TREE, "b", "indent", 3))).toEqual(["a[b[b1,b2]]", "c"]);
  });

  it("outdents to just after the parent", () => {
    expect(ids(applyMove(TREE, "b1", "outdent", 3))).toEqual(["a", "b[b2]", "b1", "c"]);
    const deep = [link("x", [link("y", [link("z")])])];
    expect(ids(applyMove(deep, "z", "outdent", 3))).toEqual(["x[y,z]"]);
  });

  it("returns the same tree for an impossible move", () => {
    expect(applyMove(TREE, "a", "up", 3)).toBe(TREE);
    expect(applyMove(TREE, "c", "down", 3)).toBe(TREE);
    expect(applyMove(TREE, "a", "indent", 3)).toBe(TREE);
    expect(applyMove(TREE, "a", "outdent", 3)).toBe(TREE);
    expect(applyMove(TREE, "c", "indent", 1)).toBe(TREE);
    expect(applyMove(TREE, "missing", "up", 3)).toBe(TREE);
  });

  it("does not change the input", () => {
    const before = JSON.stringify(TREE);
    applyMove(TREE, "c", "indent", 3);
    applyMove(TREE, "b1", "outdent", 3);
    expect(JSON.stringify(TREE)).toBe(before);
  });
});

describe("editing helpers", () => {
  it("updates and removes links anywhere", () => {
    expect(updateLink(TREE, "b2", (item) => ({ ...item, title: "Two" }))[1]?.children[1]?.title).toBe("Two");
    expect(ids(removeLink(TREE, "b"))).toEqual(["a", "c"]);
    expect(ids(removeLink(TREE, "b1"))).toEqual(["a", "b[b2]", "c"]);
  });

  it("generates unused ids", () => {
    expect(nextLinkId([])).toBe("link-1");
    expect(nextLinkId([link("link-4", [link("link-9")]), link("about")])).toBe("link-10");
    expect(nextLinkId(TREE)).toMatch(/^[a-z0-9_-]{1,32}$/);
  });

  it("writes each link's index among its siblings as its position", () => {
    const placed = withPositions(TREE);
    expect(placed.map((item) => item.position)).toEqual([0, 1, 2]);
    expect(placed[1]?.children.map((item) => item.position)).toEqual([0, 1]);
  });
});
