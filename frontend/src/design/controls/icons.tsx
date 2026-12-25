/** Drawings of choices that are a direction or a place, where a picture says it faster than a word. */
import type { ReactNode } from "react";

const lines = (...widths: [number, number][]) => widths.map(([from, to], index) => <path key={index} d={`M${from} ${5 + index * 3.5}H${to}`} />);
const TEXT = { start: lines([3, 17], [3, 11], [3, 17], [3, 11]), centre: lines([3, 17], [6, 14], [3, 17], [6, 14]), end: lines([3, 17], [9, 17], [3, 17], [9, 17]), justified: lines([3, 17], [3, 17], [3, 17], [3, 17]) };
const bars = (y1: number, h1: number, y2: number, h2: number) => (
  <>
    <rect x="5" y={y1} width="3.5" height={h1} rx="1" />
    <rect x="11.5" y={y2} width="3.5" height={h2} rx="1" />
  </>
);
const ALIGN = {
  start: (<><path d="M3 3.5h14" />{bars(6, 10, 6, 6)}</>),
  centre: (<><path d="M2.5 10h2M9 10h2M15.5 10h2" />{bars(5, 10, 7, 6)}</>),
  end: (<><path d="M3 16.5h14" />{bars(4, 10, 8, 6)}</>),
  stretch: (<><path d="M3 3.5h14M3 16.5h14" />{bars(6, 8, 6, 8)}</>),
  baseline: (<><path d="M3 12h14" />{bars(4, 8, 7, 8)}</>),
};
const blocks = (a: number, b: number) => (
  <>
    <rect x={a} y="6" width="3" height="8" rx="1" />
    <rect x={b} y="6" width="3" height="8" rx="1" />
  </>
);
const SPREAD = {
  start: (<><path d="M3 4v12" />{blocks(5, 9.5)}</>),
  centre: (<><path d="M10 4v1M10 15v1" />{blocks(6, 11)}</>),
  end: (<><path d="M17 4v12" />{blocks(7.5, 12)}</>),
  between: (<><path d="M3 4v12M17 4v12" />{blocks(5, 12)}</>),
  around: (<><path d="M2.5 4v12M17.5 4v12" />{blocks(5.5, 11.5)}</>),
  evenly: (<><path d="M2.5 4v12M17.5 4v12M10 4v12" />{blocks(5, 12)}</>),
  stretch: (<><path d="M3 4v12M17 4v12" /><rect x="5.5" y="6" width="9" height="8" rx="1" /></>),
};
const LAYOUT = {
  block: <path d="M4 5h12M4 10h12M4 15h12" />,
  column: (<><rect x="4" y="3.5" width="12" height="4" rx="1" /><rect x="4" y="9" width="12" height="4" rx="1" /><path d="m8 15 2 2 2-2" /></>),
  column_reverse: (<><rect x="4" y="7" width="12" height="4" rx="1" /><rect x="4" y="12.5" width="12" height="4" rx="1" /><path d="m8 5 2-2 2 2" /></>),
  row: (<><rect x="3" y="4" width="4" height="12" rx="1" /><rect x="8.5" y="4" width="4" height="12" rx="1" /><path d="m15 8 2 2-2 2" /></>),
  row_reverse: (<><rect x="7.5" y="4" width="4" height="12" rx="1" /><rect x="13" y="4" width="4" height="12" rx="1" /><path d="M5 8l-2 2 2 2" /></>),
  grid: (<><rect x="3.5" y="3.5" width="5.5" height="5.5" rx="1" /><rect x="11" y="3.5" width="5.5" height="5.5" rx="1" /><rect x="3.5" y="11" width="5.5" height="5.5" rx="1" /><rect x="11" y="11" width="5.5" height="5.5" rx="1" /></>),
};
const ICONS: Record<string, Record<string, ReactNode>> = { text_align: TEXT, align: ALIGN, align_self: ALIGN, spread: SPREAD, spread_self: SPREAD, cells: SPREAD, layout: LAYOUT };

export const hasIcons = (property: string, names: readonly string[]) => names.every((name) => ICONS[property]?.[name] !== undefined);

/** Mirrored by the sheet where the editor is read from right to left. */
export function ChoiceIcon({ property, name }: { property: string; name: string }) {
  return (
    <svg className="design-icon design-icon--choice" viewBox="0 0 20 20" width="20" height="20" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" focusable="false">
      {ICONS[property]?.[name]}
    </svg>
  );
}
