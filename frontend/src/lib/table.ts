/** Columns from which a table folds its rows where it has little room (see `.table--folds`). */
export const FOLDS_FROM = 3;

/**
 * What the parts of a table are, said again: some browsers forget it when the stylesheet draws a
 * folded table as blocks, and screen readers would hear loose text.
 */
export const AS = {
  table: { role: "table" },
  group: { role: "rowgroup" },
  row: { role: "row" },
  heading: { role: "columnheader" },
  name: { role: "rowheader" },
  cell: { role: "cell" },
} as const;
