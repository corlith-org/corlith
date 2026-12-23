/**
 * Compositions in the editor: the stored shape (`{ parts }`), inline runs and the operations
 * the composer performs on them, and the bridge between runs and the DOM of an editable
 * region. Nothing here reads or writes markup: runs become text nodes inside a fixed set of
 * elements built with `createElement`, and the DOM is read back as text plus those elements
 * only (anything else contributes its text). The server checks every value again on save.
 */
import type { Translate } from "../hooks/useMessages";
import type { CompositionValue, Mark, Part, PartKindName, Run } from "../types/contract";
import type { JsonValue } from "../types/json";
import { locateNode, removeNode, updateNode, type TreeNodeLike } from "./tree";

export const MARKS: readonly Mark[] = ["strong", "emphasis", "code"];

// ---------------------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------------------

/** `value` without its property `key`. */
export function omit<T extends object, K extends keyof T>(value: T, key: K): Omit<T, K> {
  return Object.fromEntries(Object.entries(value).filter(([name]) => name !== key)) as Omit<T, K>;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** `value` as a composition (anything else is an empty one: the server decides validity). */
export function asComposition(value: JsonValue | undefined): CompositionValue {
  if (isRecord(value) && Array.isArray(value.parts)) {
    return { parts: value.parts as unknown as Part[] };
  }
  return { parts: [] };
}

/** What the form sends: the composition, or `null` when it has no parts. */
export function compositionValue(composition: CompositionValue): JsonValue {
  return composition.parts.length === 0 ? null : (composition as unknown as JsonValue);
}

/** Every part id in `parts`, at any depth. */
export function partIds(parts: readonly Part[]): Set<string> {
  const ids = new Set<string>();
  const visit = (list: readonly Part[]) => {
    for (const part of list) {
      ids.add(part.id);
      visit(childrenOf(part));
    }
  };
  visit(parts);
  return ids;
}

/** A fresh part id: short, lower case, not in `taken`. */
export function newPartId(taken: ReadonlySet<string>): string {
  for (;;) {
    const id = `p${Math.random().toString(36).slice(2, 10)}`;
    if (!taken.has(id)) {
      return id;
    }
  }
}

/** The parts directly inside a container part. */
export function childrenOf(part: Part): Part[] {
  switch (part.kind) {
    case "group":
      return part.parts;
    case "columns":
      return part.columns.flatMap((column) => column.parts);
    default:
      return [];
  }
}

/** A new, empty part of `kind`. */
export function emptyPart(kind: PartKindName, id: string, taken: Set<string>): Part {
  const column = () => {
    const inner = newPartId(taken);
    taken.add(inner);
    return { parts: [{ kind: "paragraph", id: inner, text: [] } as Part] };
  };
  switch (kind) {
    case "paragraph":
      return { kind, id, text: [] };
    case "heading":
      return { kind, id, level: 2, text: [] };
    case "list":
      return { kind, id, ordered: false, items: [[]] };
    case "quote":
      return { kind, id, text: [] };
    case "code":
      return { kind, id, text: "" };
    case "separator":
      return { kind, id };
    case "image":
      return { kind, id, file: "", alt: "" };
    case "file":
      return { kind, id, file: "" };
    case "embed":
      return { kind, id, entity_type: "content", item: "" };
    case "table":
      return { kind, id, header: false, rows: [[[], []]] };
    case "columns":
      return { kind, id, columns: [column(), column()] };
    case "group":
      return { kind, id, parts: [] };
    case "piece":
      return { kind, id, plugin: "", name: "" };
  }
}

/** How many parts the composition holds, at every level. */
export function countParts(parts: readonly Part[]): number {
  return parts.reduce((total, part) => total + 1 + countParts(childrenOf(part)), 0);
}

// ---------------------------------------------------------------------------------------
// The editor's tree: containers hold their parts as children (a column is a node of its own)
// ---------------------------------------------------------------------------------------

/** One node of the editor's tree: a part (containers without their parts) or a column. */
export interface PartNode extends TreeNodeLike<PartNode> {
  id: string;
  /** `null` for a column of a `columns` part. */
  part: Part | null;
  children: PartNode[];
}

const COLUMN_MARK = "~col";

/** The parts as the editor's tree. */
export function toNodes(parts: readonly Part[]): PartNode[] {
  return parts.map((part) => {
    if (part.kind === "group") {
      return { id: part.id, part: { ...part, parts: [] }, children: toNodes(part.parts) };
    }
    if (part.kind === "columns") {
      return {
        id: part.id,
        part: { ...part, columns: [] },
        children: part.columns.map((column, index) => ({ id: `${part.id}${COLUMN_MARK}${String(index)}`, part: null, children: toNodes(column.parts) })),
      };
    }
    return { id: part.id, part, children: [] };
  });
}

/** The editor's tree as parts. */
export function fromNodes(nodes: readonly PartNode[]): Part[] {
  return nodes.flatMap((node): Part[] => {
    const part = node.part;
    if (part === null) {
      return [];
    }
    if (part.kind === "group") {
      return [{ ...part, parts: fromNodes(node.children) }];
    }
    if (part.kind === "columns") {
      return [{ ...part, columns: node.children.map((column) => ({ parts: fromNodes(column.children) })) }];
    }
    return [part];
  });
}

/** Whether `node` can hold parts (a group or a column). */
export function holdsParts(node: PartNode): boolean {
  return node.part === null || node.part.kind === "group";
}

/** The composition depth of the node `id` (a part directly in the composition is at 1). */
export function partDepth(nodes: readonly PartNode[], id: string): number {
  let depth = 0;
  let at = locateNode(nodes, id);
  while (at !== null) {
    if (at.node.part !== null) {
      depth += 1;
    }
    at = at.parentId === null ? null : locateNode(nodes, at.parentId);
  }
  return depth;
}

/** Levels of parts in a node's subtree, the node included (columns do not count). */
function partHeight(node: PartNode): number {
  const below = node.children.reduce((deepest, child) => Math.max(deepest, partHeight(child)), 0);
  return (node.part === null ? 0 : 1) + below;
}

export type PartMove = "up" | "down" | "into" | "out";

function siblingsOf(nodes: readonly PartNode[], parentId: string | null): readonly PartNode[] {
  return parentId === null ? nodes : (locateNode(nodes, parentId)?.node.children ?? []);
}

/** Where a node moved "into" goes: the previous sibling if it holds parts, or its last column. */
function intoTarget(nodes: readonly PartNode[], id: string): PartNode | null {
  const at = locateNode(nodes, id);
  if (at === null || at.node.part === null) {
    return null;
  }
  const previous = siblingsOf(nodes, at.parentId)[at.index - 1];
  if (previous === undefined || previous.part === null) {
    return null;
  }
  if (previous.part.kind === "group") {
    return previous;
  }
  if (previous.part.kind === "columns") {
    return previous.children.at(-1) ?? null;
  }
  return null;
}

/** The container part `id` sits in, and the list that part sits in (for moving out). */
function outTarget(nodes: readonly PartNode[], id: string): { container: PartNode; parentId: string | null } | null {
  const at = locateNode(nodes, id);
  if (at === null || at.parentId === null) {
    return null;
  }
  let holder = locateNode(nodes, at.parentId);
  // A column's container is its `columns` part.
  if (holder !== null && holder.node.part === null && holder.parentId !== null) {
    holder = locateNode(nodes, holder.parentId);
  }
  return holder === null ? null : { container: holder.node, parentId: holder.parentId };
}

/** Which moves a part can make, within `maxDepth` levels of parts. */
export function partMoves(nodes: readonly PartNode[], id: string, maxDepth: number): Record<PartMove, boolean> {
  const at = locateNode(nodes, id);
  if (at === null || at.node.part === null) {
    return { up: false, down: false, into: false, out: false };
  }
  const siblings = siblingsOf(nodes, at.parentId);
  const target = intoTarget(nodes, id);
  // A column counts as the level of its `columns` part: inside it is one level deeper.
  const targetDepth = target === null ? 0 : partDepth(nodes, target.id);
  return {
    up: at.index > 0,
    down: at.index < siblings.length - 1,
    into: target !== null && targetDepth + partHeight(at.node) <= maxDepth,
    out: outTarget(nodes, id) !== null,
  };
}

function withList(nodes: PartNode[], parentId: string | null, change: (list: PartNode[]) => PartNode[]): PartNode[] {
  if (parentId === null) {
    return change(nodes);
  }
  return updateNode(nodes, parentId, (node) => ({ ...node, children: change(node.children) }));
}

/** The tree after one move; unchanged when the move is impossible. */
export function movePart(nodes: PartNode[], id: string, move: PartMove, maxDepth: number): PartNode[] {
  const at = locateNode(nodes, id);
  if (at === null || !partMoves(nodes, id, maxDepth)[move]) {
    return nodes;
  }
  const { node, parentId, index } = at;
  switch (move) {
    case "up":
    case "down": {
      const other = move === "up" ? index - 1 : index + 1;
      return withList(nodes, parentId, (list) => {
        const next = [...list];
        const moved = next[other];
        if (moved !== undefined) {
          next[other] = node;
          next[index] = moved;
        }
        return next;
      });
    }
    case "into": {
      const target = intoTarget(nodes, id);
      if (target === null) {
        return nodes;
      }
      const without = removeNode(nodes, id);
      return updateNode(without, target.id, (holder) => ({ ...holder, children: [...holder.children, node] }));
    }
    case "out": {
      const target = outTarget(nodes, id);
      if (target === null) {
        return nodes;
      }
      const without = removeNode(nodes, id);
      return withList(without, target.parentId, (list) => {
        const after = list.findIndex((sibling) => sibling.id === target.container.id);
        return [...list.slice(0, after + 1), node, ...list.slice(after + 1)];
      });
    }
  }
}

/** The tree with `node` inserted into the list of `parentId` at `index`. */
export function insertNode(nodes: PartNode[], parentId: string | null, index: number, node: PartNode): PartNode[] {
  return withList(nodes, parentId, (list) => [...list.slice(0, index), node, ...list.slice(index)]);
}

// ---------------------------------------------------------------------------------------
// Runs
// ---------------------------------------------------------------------------------------

function sameStyle(a: Run, b: Run): boolean {
  const marks = (run: Run) => [...(run.marks ?? [])].sort().join(",");
  return marks(a) === marks(b) && (a.link ?? "") === (b.link ?? "");
}

function cleanRun(run: Run): Run {
  const marks = MARKS.filter((mark) => run.marks?.includes(mark));
  return {
    text: run.text,
    ...(marks.length > 0 ? { marks } : {}),
    ...(run.link !== undefined && run.link !== "" ? { link: run.link } : {}),
  };
}

/** Runs without empty texts, with neighbours of the same style merged and marks in order. */
export function normalizeRuns(runs: readonly Run[]): Run[] {
  const out: Run[] = [];
  for (const run of runs) {
    if (run.text === "") {
      continue;
    }
    const clean = cleanRun(run);
    const last = out.at(-1);
    if (last !== undefined && sameStyle(last, clean)) {
      out[out.length - 1] = { ...last, text: last.text + clean.text };
    } else {
      out.push(clean);
    }
  }
  return out;
}

export function plainText(runs: readonly Run[]): string {
  return runs.map((run) => run.text).join("");
}

/** The runs split into single characters' runs (offsets are UTF-16 code units, as the DOM's). */
function explode(runs: readonly Run[]): Run[] {
  return runs.flatMap((run) => Array.from(run.text, (char) => ({ ...run, text: char })));
}

function charRuns(runs: readonly Run[]): { run: Run; from: number; to: number }[] {
  const out: { run: Run; from: number; to: number }[] = [];
  let at = 0;
  for (const run of explode(runs)) {
    out.push({ run, from: at, to: at + run.text.length });
    at += run.text.length;
  }
  return out;
}

/** Runs `[start, end)`. */
export function sliceRuns(runs: readonly Run[], start: number, end: number): Run[] {
  return normalizeRuns(charRuns(runs).filter((char) => char.from >= start && char.to <= end).map((char) => char.run));
}

function mapRange(runs: readonly Run[], start: number, end: number, change: (run: Run) => Run): Run[] {
  return normalizeRuns(charRuns(runs).map((char) => (char.from >= start && char.to <= end ? change(char.run) : char.run)));
}

/** Whether every character of `[start, end)` carries `mark` (false for an empty range). */
export function hasMark(runs: readonly Run[], start: number, end: number, mark: Mark): boolean {
  const inside = charRuns(runs).filter((char) => char.from >= start && char.to <= end);
  return inside.length > 0 && inside.every((char) => char.run.marks?.includes(mark) === true);
}

/** `mark` on `[start, end)` when some of it lacks it, off when all of it has it. */
export function toggleMark(runs: readonly Run[], start: number, end: number, mark: Mark): Run[] {
  const on = !hasMark(runs, start, end, mark);
  return mapRange(runs, start, end, (run) => ({
    ...run,
    marks: on ? [...(run.marks ?? []).filter((m) => m !== mark), mark] : (run.marks ?? []).filter((m) => m !== mark),
  }));
}

/** `[start, end)` linked to `href` (`null`: unlinked). */
export function setLink(runs: readonly Run[], start: number, end: number, href: string | null): Run[] {
  return mapRange(runs, start, end, (run) => (href === null ? omit(run, "link") : { ...run, link: href }));
}

/** `[start, end)` replaced by plain `text`, which takes the marks (not the link) of the text before it. */
export function replaceRange(runs: readonly Run[], start: number, end: number, text: string): Run[] {
  const chars = charRuns(runs);
  const before = chars.filter((char) => char.to <= start).map((char) => char.run);
  const after = chars.filter((char) => char.from >= end).map((char) => char.run);
  const style = before.at(-1);
  const inserted: Run = { text, ...(style?.marks !== undefined ? { marks: style.marks } : {}) };
  return normalizeRuns([...before, inserted, ...after]);
}

/** The runs split at `offset`. */
export function splitRuns(runs: readonly Run[], offset: number): [Run[], Run[]] {
  const length = plainText(runs).length;
  return [sliceRuns(runs, 0, offset), sliceRuns(runs, offset, length)];
}

/** Characters no address may contain: spaces, controls, backslashes, invisible and reordering ones. */
function unsafeInAddress(char: string): boolean {
  const code = char.codePointAt(0) ?? 0;
  return (
    /\s/.test(char) ||
    char === "\\" ||
    code < 0x20 ||
    (code >= 0x7f && code <= 0x9f) ||
    (code >= 0x200b && code <= 0x200f) ||
    (code >= 0x202a && code <= 0x202e) ||
    (code >= 0x2060 && code <= 0x2064) ||
    (code >= 0x2066 && code <= 0x2069) ||
    code === 0xfeff
  );
}

/** Why `href` cannot be a link under `rules`, if it cannot (the server checks it again). */
export function linkProblem(href: string, rules: { readonly schemes: readonly string[]; readonly relative: boolean }, t: Translate): string | null {
  const text = href.trim();
  if (text === "" || text.length > 2048 || Array.from(text).some(unsafeInAddress)) {
    return t("ui-link-invalid");
  }
  const lower = text.toLowerCase();
  for (const scheme of ["https", "http", "mailto"]) {
    if (lower.startsWith(`${scheme}:`)) {
      if (!rules.schemes.includes(scheme)) {
        return t("ui-link-scheme", { scheme });
      }
      if (scheme === "mailto") {
        return /^mailto:[^/<>"]+@[^/<>"]+$/i.test(text) ? null : t("ui-link-invalid-email");
      }
      return /^https?:\/\/[^/?#@:]+/i.test(text) ? null : t("ui-link-invalid-web");
    }
  }
  if (text.startsWith("/") && !text.startsWith("//")) {
    return rules.relative ? null : t("ui-link-relative");
  }
  return t("ui-link-unknown");
}

// ---------------------------------------------------------------------------------------
// Runs and the DOM of an editable region
// ---------------------------------------------------------------------------------------

const MARK_TAGS: Record<Mark, string> = { strong: "strong", emphasis: "em", code: "code" };

/** Fill `root` with `runs`: text nodes in `strong`/`em`/`code` and link elements, built with `createElement`. */
export function renderRuns(root: HTMLElement, runs: readonly Run[]): void {
  const doc = root.ownerDocument;
  root.replaceChildren();
  for (const run of runs) {
    let node: Node = doc.createTextNode(run.text);
    for (const mark of [...(run.marks ?? [])].reverse()) {
      const element = doc.createElement(MARK_TAGS[mark]);
      element.append(node);
      node = element;
    }
    if (run.link !== undefined) {
      // Not a live link while editing: the address is data, shown on hover.
      const element = doc.createElement("span");
      element.className = "composer__link";
      element.dataset.link = run.link;
      element.title = run.link;
      element.append(node);
      node = element;
    }
    root.append(node);
  }
}

/** The runs `root` holds: its text, with marks and links from a fixed set of elements only. */
export function readRuns(root: Node): Run[] {
  const runs: Run[] = [];
  const walk = (node: Node, marks: Mark[], link: string | undefined) => {
    if (node.nodeType === Node.TEXT_NODE) {
      runs.push({ text: node.textContent ?? "", marks, ...(link === undefined ? {} : { link }) });
      return;
    }
    if (!(node instanceof Element)) {
      return;
    }
    if (node.tagName === "BR") {
      runs.push({ text: "\n", marks, ...(link === undefined ? {} : { link }) });
      return;
    }
    const tag = node.tagName;
    const next = [...marks];
    if ((tag === "STRONG" || tag === "B") && !next.includes("strong")) next.push("strong");
    if ((tag === "EM" || tag === "I") && !next.includes("emphasis")) next.push("emphasis");
    if (tag === "CODE" && !next.includes("code")) next.push("code");
    const own = node instanceof HTMLElement && node.dataset.link !== undefined ? node.dataset.link : link;
    for (const child of node.childNodes) {
      walk(child, next, own);
    }
  };
  for (const child of root.childNodes) {
    walk(child, [], undefined);
  }
  return normalizeRuns(runs);
}

/** The offset of (`node`, `offset`) in the text of `root`. */
function textOffset(root: Node, node: Node, offset: number): number {
  let total = 0;
  const walker = root.ownerDocument?.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  if (walker === undefined) {
    return 0;
  }
  if (node.nodeType !== Node.TEXT_NODE) {
    // An element boundary: the text before its `offset`-th child.
    const child = node.childNodes[offset];
    let current = walker.nextNode();
    while (current !== null) {
      if (child !== undefined && (current === child || child.contains(current))) {
        return total;
      }
      if (child === undefined && !node.contains(current)) {
        break;
      }
      total += current.textContent?.length ?? 0;
      current = walker.nextNode();
    }
    return total;
  }
  let current = walker.nextNode();
  while (current !== null) {
    if (current === node) {
      return total + offset;
    }
    total += current.textContent?.length ?? 0;
    current = walker.nextNode();
  }
  return total;
}

/** The selection inside `root` as text offsets, if it is inside it. */
export function selectionIn(root: HTMLElement): { start: number; end: number } | null {
  const selection = root.ownerDocument.getSelection();
  if (selection === null || selection.rangeCount === 0) {
    return null;
  }
  const range = selection.getRangeAt(0);
  if (!root.contains(range.startContainer) || !root.contains(range.endContainer)) {
    return null;
  }
  const start = textOffset(root, range.startContainer, range.startOffset);
  const end = textOffset(root, range.endContainer, range.endOffset);
  return { start: Math.min(start, end), end: Math.max(start, end) };
}

/** Put the selection on `[start, end)` of the text of `root`. */
export function select(root: HTMLElement, start: number, end: number = start): void {
  const doc = root.ownerDocument;
  const selection = doc.getSelection();
  if (selection === null) {
    return;
  }
  const point = (wanted: number): [Node, number] => {
    const walker = doc.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    let total = 0;
    let current = walker.nextNode();
    let last: Node | null = null;
    while (current !== null) {
      const length = current.textContent?.length ?? 0;
      if (wanted <= total + length) {
        return [current, wanted - total];
      }
      total += length;
      last = current;
      current = walker.nextNode();
    }
    return last === null ? [root, 0] : [last, last.textContent?.length ?? 0];
  };
  const range = doc.createRange();
  const [startNode, startOffset] = point(start);
  const [endNode, endOffset] = point(end);
  range.setStart(startNode, startOffset);
  range.setEnd(endNode, endOffset);
  selection.removeAllRanges();
  selection.addRange(range);
}

/** A human name for a part, for labels and announcements. */
export function partName(part: Part, labels: Readonly<Partial<Record<PartKindName, string>>>): string {
  const label = labels[part.kind] ?? part.kind;
  switch (part.kind) {
    case "paragraph":
    case "heading":
    case "quote": {
      const text = plainText(part.text).trim();
      return text === "" ? label : `${label} “${text.length > 30 ? `${text.slice(0, 30)}…` : text}”`;
    }
    default:
      return label;
  }
}
