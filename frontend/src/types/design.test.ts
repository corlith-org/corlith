import { expect, test } from "vitest";
import { TABLE } from "../design/compile/compile";
import type { ColourToken, DesignedKind, DesignedPart, DesignedRun, LinePattern, OwnDesign, PartEdge, PropertyName } from "./design";

// Each record must name every member of its type (the type checker sees to that), so comparing
// its keys with the table's compares the type with the table.
const PROPERTIES: Record<PropertyName, true> = {
  layout: true, grid_columns: true, grid_rows: true, grid_flow: true, gap: true, align: true, spread: true, cells: true, lines: true, wrap: true,
  align_self: true, spread_self: true, order: true, grow: true, shrink: true, basis: true, column_span: true, row_span: true,
  width: true, min_width: true, max_width: true, height: true, min_height: true, max_height: true, proportion: true, overflow: true,
  padding: true, margin: true, position: true, inset: true, stack: true, type: true, font: true, font_size: true, font_weight: true,
  font_style: true, letter_case: true, line_height: true, letter_spacing: true, word_spacing: true, text_align: true, text_line: true,
  text_wrap: true, text_columns: true, text_direction: true, list_mark: true, drop: true, text_colour: true, text_outline: true, text_shadow: true,
  background: true, text_fill: true, border_style: true, border_width: true, border_colour: true, radius: true, shadow: true, opacity: true,
  filter: true, backdrop: true, blend: true, transform: true, anchor_point: true, shape: true, speed: true, picture_fit: true, picture_point: true,
};
const KINDS: Record<DesignedKind, true> = {
  paragraph: true, heading: true, list: true, quote: true, code: true, table: true, image: true, file: true, embed: true, separator: true,
  group: true, columns: true, box: true, spacer: true, button: true, icon: true, icon_list: true, video: true, audio: true, shape_text: true, notice: true,
  tabs: true, accordion: true, slides: true, flip: true, side_panel: true, hint: true, counter: true, progress: true, rating: true,
  countdown: true, chart: true, gallery: true, compare: true, map: true, listing: true, menu: true, terms: true, search: true, trail: true,
  site: true, item: true, piece: true, changing_text: true,
};
const COLOURS: Record<ColourToken, true> = { text: true, muted: true, background: true, surface: true, accent: true, accent_text: true, link: true };

const sorted = (values: string[]) => [...values].sort();

test("the contract's looks are the table's properties", () => {
  expect(sorted(Object.keys(PROPERTIES))).toEqual(sorted(TABLE.properties.map((property) => property.name)));
});

test("the contract's kinds of part are the table's", () => {
  // `page` is the page itself, not a part, and has one area.
  expect(TABLE.kinds.page).toEqual({ self: ["box", "holder", "text"] });
  expect(sorted(Object.keys(KINDS))).toEqual(sorted(Object.keys(TABLE.kinds).filter((kind) => kind !== "page")));
});

test("the contract's theme colours are the table's", () => {
  expect(sorted(Object.keys(COLOURS))).toEqual(sorted(Object.keys(TABLE.colours)));
});

test("the contract's drawings are the table's", () => {
  const patterns: Record<LinePattern["name"], true> = { wave: true, zigzag: true, dots: true, scallops: true };
  expect(sorted(Object.keys(patterns))).toEqual(sorted(TABLE.drawings.patterns ?? []));
  const edges: Record<PartEdge["shape"], true> = { slope: true, curve: true, wave: true, triangle: true, zigzag: true, steps: true };
  expect(sorted(Object.keys(edges))).toEqual(sorted(TABLE.drawings.edges ?? []));
});

test("the contract's units are the table's", () => {
  // Thousandths of a per cent, milliseconds, thousandths of a degree.
  expect(TABLE.types.percent).toMatchObject({ type: "number", max: 100_000, unit: "%" });
  expect(TABLE.properties.find(({ name }) => name === "speed")?.value).toMatchObject({ fields: { time: { value: { type: "whole", unit: "ms" } } } });
  expect(TABLE.types.linear).toMatchObject({ fields: { angle: { value: { type: "number", max: 360_000, unit: "deg" } } } });
  expect(TABLE.limits).toMatchObject({ slide_ms_min: 2_000, slide_ms_max: 60_000, motion_ms: 10_000 });
});

// Held by the type checker: what must not be written is marked, and the mark fails when it can be.
test("the contract says what the server takes", () => {
  const runs: DesignedRun[] = [{ text: "a", marks: ["underline"], colour: "accent" }];
  const parts: DesignedPart[] = [
    { kind: "paragraph", id: "a", text: runs },
    { kind: "heading", id: "b", level: 2, text: runs },
    { kind: "list", id: "c", ordered: false, items: [runs] },
    { kind: "image", id: "d", file: "f", alt: "A", caption: runs },
    { kind: "table", id: "e", header: false, rows: [[runs]] },
    { kind: "notice", id: "f", tone: "error", text: runs },
    { kind: "code", id: "g", text: "a" },
    // @ts-expect-error a colour of the theme by name, and no other
    { kind: "paragraph", id: "h", text: [{ text: "a", colour: "#ff0000" }] },
  ];
  const on: OwnDesign = { version: 1 };
  const off: OwnDesign = { version: 1, off: true };
  // @ts-expect-error left out, never false
  const refused: OwnDesign = { version: 1, off: false };
  expect([parts.length, on.off, off.off, refused.off]).toEqual([8, undefined, true, false]);
});
