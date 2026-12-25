import { describe, expect, it } from "vitest";
import { t } from "../test/messages";
import type { Part, Run } from "../types/contract";
import {
  asComposition,
  childrenOf,
  compositionValue,
  countParts,
  emptyPart,
  fromNodes,
  hasMark,
  insertNode,
  linkProblem,
  movePart,
  newPartId,
  normalizeRuns,
  omit,
  partDepth,
  partIds,
  partMoves,
  partName,
  plainText,
  readRuns,
  renderRuns,
  replaceRange,
  select,
  selectionIn,
  setLink,
  sliceRuns,
  splitRuns,
  toNodes,
  toggleMark,
} from "./composition";

const runs = (...items: Run[]): Run[] => items;
const p = (id: string, text = ""): Part => ({ kind: "paragraph", id, text: text === "" ? [] : [{ text }] });

describe("runs", () => {
  it("normalise, slice, split and replace by text offsets", () => {
    const text = runs({ text: "Hello " }, { text: "big", marks: ["strong"] }, { text: "" }, { text: " world", marks: [] });
    expect(normalizeRuns(text)).toEqual([{ text: "Hello " }, { text: "big", marks: ["strong"] }, { text: " world" }]);
    expect(plainText(text)).toBe("Hello big world");
    expect(sliceRuns(text, 4, 8)).toEqual([{ text: "o " }, { text: "bi", marks: ["strong"] }]);
    expect(splitRuns(text, 6)).toEqual([[{ text: "Hello " }], [{ text: "big", marks: ["strong"] }, { text: " world" }]]);
    // Inserted text takes the marks of the text before it, never its link.
    expect(replaceRange([{ text: "ab", marks: ["emphasis"], link: "/x" }], 2, 2, "c")).toEqual([
      { text: "ab", marks: ["emphasis"], link: "/x" },
      { text: "c", marks: ["emphasis"] },
    ]);
    expect(replaceRange(text, 0, 6, "")).toEqual([{ text: "big", marks: ["strong"] }, { text: " world" }]);
  });

  it("toggle marks and links on a range", () => {
    const text = runs({ text: "abcdef" });
    const bold = toggleMark(text, 1, 4, "strong");
    expect(bold).toEqual([{ text: "a" }, { text: "bcd", marks: ["strong"] }, { text: "ef" }]);
    expect(hasMark(bold, 1, 4, "strong")).toBe(true);
    expect(hasMark(bold, 0, 4, "strong")).toBe(false);
    expect(hasMark(bold, 2, 2, "strong")).toBe(false);
    expect(toggleMark(bold, 1, 4, "strong")).toEqual([{ text: "abcdef" }]);
    // Partly marked: the whole range gets it.
    expect(toggleMark(bold, 0, 6, "strong")).toEqual([{ text: "abcdef", marks: ["strong"] }]);
    const linked = setLink(text, 0, 3, "https://example.com");
    expect(linked).toEqual([{ text: "abc", link: "https://example.com" }, { text: "def" }]);
    expect(setLink(linked, 0, 6, null)).toEqual([{ text: "abcdef" }]);
    expect(omit({ a: 1, b: 2 }, "a")).toEqual({ b: 2 });
  });

  it("allow only safe links of the kinds the format keeps", () => {
    const all = { schemes: ["http", "https", "mailto"], relative: true };
    expect(linkProblem("https://example.com/a?b=1", all, t)).toBeNull();
    expect(linkProblem("/about", all, t)).toBeNull();
    expect(linkProblem("mailto:a@example.com", all, t)).toBeNull();
    for (const bad of ["javascript:alert(1)", "JAVASCRIPT:alert(1)", "data:text/html,x", "//evil.example", "/\\evil", "https://", "https://a b", "mailto:x", "#top", "", "https://example.com/‮gpj"]) {
      expect(linkProblem(bad, all, t), bad).not.toBeNull();
    }
    expect(linkProblem("/about", { schemes: ["https"], relative: false }, t)).not.toBeNull();
    expect(linkProblem("http://example.com", { schemes: ["https"], relative: false }, t)).not.toBeNull();
  });

  it("refuse C1 control characters, as the server does (twelfth review C15)", () => {
    const all = { schemes: ["http", "https", "mailto"], relative: true };
    for (const code of [0x80, 0x85, 0x9b, 0x9f]) {
      const bad = `https://example.com/${String.fromCodePoint(code)}x`;
      expect(linkProblem(bad, all, t), code.toString(16)).not.toBeNull();
    }
    expect(linkProblem("https://example.com/é", all, t)).toBeNull();
  });
});

describe("runs in the DOM", () => {
  it("are built from elements, never from markup, and read back strictly", () => {
    const root = document.createElement("div");
    renderRuns(root, [{ text: "<img src=x onerror=alert(1)>", marks: ["strong", "emphasis"] }, { text: " go", link: "/about" }]);
    expect(root.querySelector("img")).toBeNull();
    expect(root.querySelector("strong em, em strong")).not.toBeNull();
    expect(root.querySelector("[data-link='/about']")?.textContent).toBe(" go");
    expect(root.querySelector("a")).toBeNull();
    expect(readRuns(root)).toEqual([
      { text: "<img src=x onerror=alert(1)>", marks: ["strong", "emphasis"] },
      { text: " go", link: "/about" },
    ]);
  });

  it("reduce anything else that got into the region to text", () => {
    const root = document.createElement("div");
    const foreign = document.createElement("span");
    foreign.setAttribute("style", "color:red");
    foreign.setAttribute("onclick", "alert(1)");
    foreign.append("styled");
    const bold = document.createElement("b");
    bold.append("bold");
    const anchor = document.createElement("a");
    anchor.setAttribute("href", "javascript:alert(1)");
    anchor.append("click");
    root.append("a", document.createElement("br"), foreign, bold, anchor);
    expect(readRuns(root)).toEqual([{ text: "a\nstyled" }, { text: "bold", marks: ["strong"] }, { text: "click" }]);
  });

  it("are read from a region in a frame, whose elements are another window's", () => {
    const frame = document.createElement("iframe");
    document.body.append(frame);
    const inside = frame.contentDocument;
    const root = inside?.createElement("div");
    if (inside === null || root === undefined) {
      throw new Error("the frame has a document");
    }
    inside.body.append(root);
    const runs: Run[] = [{ text: "Hello " }, { text: "big", marks: ["strong"] }, { text: " world\n", link: "/about" }];
    renderRuns(root, runs);
    expect(root.querySelector("strong")).not.toBeInstanceOf(Element);
    expect(readRuns(root)).toEqual(runs);
    select(root, 4, 8);
    expect(selectionIn(root)).toEqual({ start: 4, end: 8 });
    frame.remove();
  });

  it("keeps what a designed page's runs carry beside these", () => {
    const root = document.createElement("div");
    const runs = [{ text: "a", marks: ["underline", "raised"] }, { text: "b", marks: ["strike"], colour: "token:accent", link: "/x" }, { text: "c", marks: ["lowered"] }] as unknown as Run[];
    renderRuns(root, runs);
    expect(readRuns(root)).toEqual(runs);
    // One colour is not another.
    expect(normalizeRuns([{ text: "a", colour: "x" }, { text: "b", colour: "y" }] as unknown as Run[])).toHaveLength(2);
  });

  it("map the selection to text offsets and back", () => {
    const root = document.createElement("div");
    document.body.append(root);
    renderRuns(root, [{ text: "Hello " }, { text: "big", marks: ["strong"] }, { text: " world" }]);
    select(root, 4, 8);
    expect(selectionIn(root)).toEqual({ start: 4, end: 8 });
    select(root, 100);
    expect(selectionIn(root)).toEqual({ start: 15, end: 15 });
    const outside = document.createElement("p");
    outside.append("x");
    document.body.append(outside);
    select(outside, 0, 1);
    expect(selectionIn(root)).toBeNull();
    root.remove();
    outside.remove();
  });
});

describe("parts", () => {
  it("are made empty per kind, counted and named", () => {
    const taken = new Set<string>();
    const columns = emptyPart("columns", "c", taken);
    expect(columns.kind === "columns" && columns.columns.length).toBe(2);
    expect(countParts([columns, p("x")])).toBe(4);
    expect(childrenOf(columns)).toHaveLength(2);
    for (const kind of ["paragraph", "heading", "list", "quote", "code", "separator", "image", "file", "embed", "table", "group"] as const) {
      expect(emptyPart(kind, "k", new Set()).kind).toBe(kind);
    }
    const id = newPartId(new Set(["p1"]));
    expect(id).toMatch(/^p[a-z0-9]+$/);
    expect(partIds([columns]).size).toBe(3);
    expect(partName(p("a", "Hello there"), { paragraph: "Paragraph" })).toBe("Paragraph “Hello there”");
    expect(partName(p("a"), { paragraph: "Paragraph" })).toBe("Paragraph");
    expect(asComposition({ parts: [] })).toEqual({ parts: [] });
    expect(asComposition("junk")).toEqual({ parts: [] });
    expect(compositionValue({ parts: [] })).toBeNull();
  });

  it("move up, down, into groups and columns and out again, within the depth", () => {
    const parts: Part[] = [
      p("a"),
      { kind: "group", id: "g", parts: [p("b")] },
      p("c"),
      { kind: "columns", id: "cols", columns: [{ parts: [p("d")] }, { parts: [] }] },
      p("e"),
    ];
    const nodes = toNodes(parts);
    expect(fromNodes(nodes)).toEqual(parts);
    expect(partDepth(nodes, "b")).toBe(2);
    expect(partDepth(nodes, "d")).toBe(2);
    expect(partMoves(nodes, "a", 3)).toEqual({ up: false, down: true, into: false, out: false });
    // `c` follows the group: into it, at its end.
    const into = movePart(nodes, "c", "into", 3);
    expect(fromNodes(into)[1]).toEqual({ kind: "group", id: "g", parts: [p("b"), p("c")] });
    // `e` follows the columns: into the last column.
    const intoColumn = fromNodes(movePart(nodes, "e", "into", 3));
    expect(intoColumn[3]).toEqual({ kind: "columns", id: "cols", columns: [{ parts: [p("d")] }, { parts: [p("e")] }] });
    // Out of a column: right after the columns part.
    const out = fromNodes(movePart(nodes, "d", "out", 3));
    expect(out.map((part) => part.id)).toEqual(["a", "g", "c", "cols", "d", "e"]);
    // Up and down.
    expect(fromNodes(movePart(nodes, "c", "up", 3)).map((part) => part.id)).toEqual(["a", "c", "g", "cols", "e"]);
    expect(fromNodes(movePart(nodes, "a", "down", 3)).map((part) => part.id)).toEqual(["g", "a", "c", "cols", "e"]);
    // Not deeper than allowed: with one level, nothing goes into a container.
    expect(partMoves(nodes, "c", 1).into).toBe(false);
    expect(movePart(nodes, "c", "into", 1)).toBe(nodes);
    // A column is not a part: it does not move.
    expect(partMoves(nodes, "cols~col0", 3)).toEqual({ up: false, down: false, into: false, out: false });
    const inserted = insertNode(nodes, "g", 0, { id: "z", part: p("z"), children: [] });
    expect(fromNodes(inserted)[1]).toEqual({ kind: "group", id: "g", parts: [p("z"), p("b")] });
  });
});
