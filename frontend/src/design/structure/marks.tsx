/** The signs of the structure list: what a part has that its name does not tell. */
import type { ReactNode } from "react";
import type { Translate } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";
import type { AreaStyles, Look, PartDesign } from "../../types/design";
import type { DesignActions } from "../move/actions";
import { shortName } from "../store/words";

export type Sign = "motion" | "position" | "conditions" | "device";

export const MARK_NAMES: Record<Sign, string> = {
  motion: messageId("admin-design-sign-motion"),
  position: messageId("admin-design-sign-position"),
  conditions: messageId("admin-design-sign-conditions"),
  device: messageId("admin-design-sign-device"),
};

/** Out of the flow of the page, on any device. */
function isPlaced(styles: AreaStyles | undefined): boolean {
  const looks: (Look | undefined)[] = [styles?.base, ...Object.values(styles?.at ?? {})];
  return looks.some((look) => (look?.position !== undefined && look.position !== "normal" && look.position !== "relative") || look?.stack !== undefined);
}

export function marksOf(entry: PartDesign | undefined): Sign[] {
  return [
    ...(entry?.conditions === undefined ? [] : ["conditions" as const]),
    ...((entry?.hide_on ?? []).length === 0 ? [] : ["device" as const]),
    ...(isPlaced(entry?.styles?.self) ? ["position" as const] : []),
    ...(entry?.motion === undefined && entry?.scroll === undefined ? [] : ["motion" as const]),
  ];
}

function Small({ children }: { children: ReactNode }) {
  return (
    <svg className="design-icon" viewBox="0 0 20 20" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" focusable="false">
      {children}
    </svg>
  );
}

const DRAWINGS: Record<Sign, ReactNode> = {
  motion: <path d="M3 7h8M3 10h5M3 13h8M12 5l5 5-5 5" />,
  position: <path d="M10 3v8M6.500 6h7M10 11l-2 6 2-2 2 2z" />,
  conditions: (
    <>
      <rect x="4.500" y="9" width="11" height="8" rx="1.500" />
      <path d="M7 9V6.500a3 3 0 0 1 6 0V9" />
    </>
  ),
  device: (
    <>
      <rect x="6" y="2.500" width="8" height="15" rx="1.500" />
      <path d="M3 16 17 4" />
    </>
  ),
};

export function MarkIcon({ mark }: { mark: Sign }) {
  return <Small>{DRAWINGS[mark]}</Small>;
}

export function EyeIcon({ open }: { open: boolean }) {
  return (
    <Small>
      <path d="M2.500 10S5 5 10 5s7.500 5 7.500 5-2.500 5-7.500 5-7.500-5-7.500-5z" />
      <circle cx="10" cy="10" r="2.200" />
      {!open && <path d="M3.500 16.500 16.500 3.500" />}
    </Small>
  );
}

export function OpenIcon({ open }: { open: boolean }) {
  return <Small>{open ? <path d="m6 4 4 4 4-4M6 11l4 4 4-4" /> : <path d="m6 8 4-4 4 4M6 15l4-4 4 4" />}</Small>;
}

/** Say that `ids` are hidden while editing, or shown again. */
export function sayHidden(t: Translate, actions: DesignActions, hidden: boolean, ids: readonly string[]): void {
  const [only] = ids;
  if (only !== undefined) {
    const name = ids.length === 1 ? shortName(t, actions.store.doc, only) : t("admin-design-parts-count", { count: ids.length });
    actions.say(t(hidden ? "admin-design-said-hidden" : "admin-design-said-shown", { name }));
  }
}
