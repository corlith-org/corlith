/** Plain words as parts: paragraphs, and a table where the words are cells of a spreadsheet. */
import type { DesignedPart, DesignedRun } from "../../types/design";
import { TABLE_COLUMNS, TABLE_ROWS, withinLimits } from "./limits";
import { cleanText, type Report } from "./report";

const run = (text: string): DesignedRun[] => (text === "" ? [] : [{ text }]);

export function paragraphs(runs: readonly DesignedRun[], newId: () => string): DesignedPart[] {
  return withinLimits(runs).map((text) => ({ kind: "paragraph", id: newId(), text }));
}

/** `rows` as tables within the limits: a long one is several, a heading row said again in each. */
export function tables(rows: readonly (readonly DesignedRun[][])[], header: boolean, newId: () => string, report: Report): DesignedPart[] {
  const isEmpty = (cell: readonly DesignedRun[] | undefined) => (cell ?? []).every(({ text }) => text.trim() === "");
  const width = Math.max(0, ...rows.map((row) => row.findLastIndex((cell) => !isEmpty(cell)) + 1));
  const last = rows.findLastIndex((row) => row.some((cell) => !isEmpty(cell)));
  if (width === 0 || last < 0) {
    return [];
  }
  report.add("columns", width - TABLE_COLUMNS);
  const columns = Math.min(width, TABLE_COLUMNS);
  // A cell is one text: what is over the limit of one goes on in the row below.
  const even = rows.slice(0, last + 1).flatMap((row) => {
    const cells = Array.from({ length: columns }, (_, index) => withinLimits(row[index] ?? []));
    return Array.from({ length: Math.max(1, ...cells.map((texts) => texts.length)) }, (_, line) => cells.map((texts) => texts[line] ?? []));
  });
  const [first] = even;
  const headed = header && even.length > 1 && first !== undefined;
  const body = headed ? even.slice(1) : even;
  const each = headed ? TABLE_ROWS - 1 : TABLE_ROWS;
  return Array.from({ length: Math.ceil(body.length / each) }, (_, index) => {
    const some = body.slice(index * each, (index + 1) * each);
    return { kind: "table", id: newId(), header: headed, rows: headed ? [first, ...some] : some };
  });
}

/** The cells of `text` when it is a copy out of a spreadsheet: rows of tabs, a cell with line breaks in quotes. */
export function cellsOf(text: string): string[][] | null {
  if (!text.includes("\t")) {
    return null;
  }
  const rows: string[][] = [[]];
  // A quoted cell ends at the quote that a tab, a line end or the end follows.
  const quoted = /"([^"]*(?:""[^"]*)*)"(?=\t|\n|$)/y;
  const plain = /[^\t\n]*/y;
  let at = 0;
  while (at <= text.length) {
    quoted.lastIndex = at;
    plain.lastIndex = at;
    const found = quoted.exec(text);
    const words = found?.[0] ?? plain.exec(text)?.[0] ?? "";
    rows.at(-1)?.push(found?.[1]?.replaceAll('""', '"') ?? words);
    at += words.length;
    if (text[at] === "\n") {
      rows.push([]);
    }
    at += 1;
  }
  const filled = rows.filter((row) => row.some((cell) => cell.trim() !== ""));
  // Words with a tab here and there are no table.
  return filled.length > 1 && filled.every((row) => row.length > 1) ? filled : null;
}

export function readText(given: string, newId: () => string, report: Report): DesignedPart[] {
  const text = cleanText(given, report, { tabs: true }).replace(/^\n+/, "").trimEnd();
  const cells = cellsOf(text);
  if (cells !== null) {
    return tables(cells.map((row) => row.map((cell) => run(cell.trim()))), false, newId, report);
  }
  const spaced = text.replaceAll("\t", " ");
  // With empty lines between them, single line ends are breaks inside a paragraph.
  return (/\n[ ]*\n/.test(spaced) ? spaced.split(/\n(?:[ ]*\n)+/) : spaced.split("\n")).flatMap((words) => paragraphs(run(words.trim()), newId));
}
