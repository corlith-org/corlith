/** The editor's own small drawings: one line weight, the colour of the text beside them, never read out. */
import type { ReactNode } from "react";
import type { DesignedKind } from "../../types/design";

function Icon({ children }: { children: ReactNode }) {
  return (
    <svg className="design-icon" viewBox="0 0 20 20" width="20" height="20" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" focusable="false">
      {children}
    </svg>
  );
}

const DRAWINGS: Partial<Record<DesignedKind, ReactNode>> = {
  heading: <path d="M5 4v12M15 4v12M5 10h10" />,
  paragraph: <path d="M3 5h14M3 10h14M3 15h9" />,
  button: (
    <>
      <rect x="2.5" y="6" width="15" height="8" rx="2.5" />
      <path d="M7 10h6" />
    </>
  ),
  box: <rect x="3" y="4" width="14" height="12" rx="1.5" />,
  group: <rect x="3" y="4" width="14" height="12" rx="1.5" strokeDasharray="2.5 2.5" />,
  columns: (
    <>
      <rect x="3" y="4" width="6" height="12" rx="1" />
      <rect x="11" y="4" width="6" height="12" rx="1" />
    </>
  ),
  list: <path d="M7.5 5H17M7.5 10H17M7.5 15H17M3.5 5h.01M3.5 10h.01M3.5 15h.01" />,
  quote: <path d="M4 5v10M8 6h9M8 10h9M8 14h5" />,
  notice: (
    <>
      <circle cx="10" cy="10" r="7" />
      <path d="M10 9.5V14M10 6.5h.01" />
    </>
  ),
  table: (
    <>
      <rect x="3" y="4" width="14" height="12" rx="1" />
      <path d="M3 8h14M3 12h14M8 4v12" />
    </>
  ),
  code: <path d="m7 6-4 4 4 4M13 6l4 4-4 4" />,
  separator: <path d="M3 10h14" />,
  spacer: <path d="M4 4h12M4 16h12M10 7v6M8 8.5 10 6.5l2 2M8 11.5l2 2 2-2" />,
  tabs: (
    <>
      <rect x="3" y="7" width="14" height="9" rx="1" />
      <path d="M3 7V4.5h5V7M8 4.5h5V7" />
    </>
  ),
  accordion: (
    <>
      <rect x="3" y="3.5" width="14" height="5" rx="1" />
      <rect x="3" y="11.5" width="14" height="5" rx="1" />
    </>
  ),
  slides: (
    <>
      <rect x="5" y="5" width="10" height="8" rx="1" />
      <path d="M2.5 7v4M17.5 7v4M8.5 16h.01M11.5 16h.01" />
    </>
  ),
  image: (
    <>
      <rect x="3" y="4" width="14" height="12" rx="1.5" />
      <path d="m4 14 4-4 3 3 2-2 3.5 3.5M13.5 7.5h.01" />
    </>
  ),
  search: (
    <>
      <circle cx="9" cy="9" r="5" />
      <path d="m13 13 4 4" />
    </>
  ),
  rating: <path d="m10 3.5 2 4.3 4.7.6-3.5 3.2.9 4.7L10 14l-4.1 2.3.9-4.7-3.5-3.2 4.7-.6z" />,
  progress: (
    <>
      <rect x="2.5" y="8" width="15" height="4" rx="2" />
      <path d="M5 10h5" />
    </>
  ),
  counter: <path d="M5 7.5 7.5 6v8M12 7.2c.5-1 3.5-1.6 3.5.8 0 2-3.7 3-3.7 6h4" />,
};

const OTHER = (
  <>
    <rect x="3.5" y="3.5" width="13" height="13" rx="2" />
    <path d="M10 7v6M7 10h6" />
  </>
);

export function KindIcon({ kind }: { kind: DesignedKind }) {
  return <Icon>{DRAWINGS[kind] ?? OTHER}</Icon>;
}

const ACTIONS = {
  close: <path d="M5 5l10 10M15 5 5 15" />,
  undo: <path d="M7 5 3.5 8.5 7 12M4 8.5h7.5a4 4 0 0 1 0 8H9" />,
  redo: <path d="m13 5 3.5 3.5L13 12M16 8.5H8.5a4 4 0 0 0 0 8H11" />,
  wide: (
    <>
      <rect x="2.5" y="4" width="15" height="10" rx="1" />
      <path d="M7 17h6" />
    </>
  ),
  tablet: (
    <>
      <rect x="4.500" y="2.500" width="11" height="15" rx="1.500" />
      <path d="M9.500 15h1" />
    </>
  ),
  phone: (
    <>
      <rect x="6" y="2.500" width="8" height="15" rx="1.500" />
      <path d="M9.500 15h1" />
    </>
  ),
  panel: (
    <>
      <rect x="2.500" y="4" width="15" height="12" rx="1.500" />
      <path d="M8 4v12" />
    </>
  ),
  keys: (
    <>
      <rect x="2" y="5" width="16" height="10" rx="1.500" />
      <path d="M5 8h.01M8 8h.01M11 8h.01M14 8h.01M6.500 12h7" />
    </>
  ),
  down: <path d="m6 8 4 4 4-4" />,
  higher: <path d="M10 16V4M5 9l5-5 5 5" />,
  lower: <path d="M10 4v12M5 11l5 5 5-5" />,
  done: <path d="m4 10.500 4 4 8-9" />,
  write: <path d="M4 16l1-4 8.500-8.500 3 3L8 15zM12 5l3 3" />,
  settings: (
    <>
      <path d="M3 6h7M14 6h3M3 14h3M10 14h7" />
      <circle cx="12" cy="6" r="2" />
      <circle cx="8" cy="14" r="2" />
    </>
  ),
  search: (
    <>
      <circle cx="9" cy="9" r="5" />
      <path d="m13 13 4 4" />
    </>
  ),
  history: <path d="M3.500 10A6.500 6.500 0 1 0 6 4.900M3.500 3.500v3.500H7M10 6.500V10l2.500 2" />,
} satisfies Record<string, ReactNode>;

export function ActionIcon({ name }: { name: keyof typeof ACTIONS }) {
  return <Icon>{ACTIONS[name]}</Icon>;
}
