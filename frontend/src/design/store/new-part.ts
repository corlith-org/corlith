/**
 * A new part of each kind that can stand on the page as it is, with words to write over. Kinds
 * that need a choice first (a file, a listing, a menu, a place, a piece) are not made here: a
 * part without it would be refused when the page is saved.
 */
import type { Translate } from "../../hooks/useMessages";
import type { DesignedKind, DesignedPart, PartItem } from "../../types/design";

const READY = [
  "heading", "paragraph", "button", "box", "columns", "list", "quote", "notice", "table", "code", "separator", "spacer", "group",
  "tabs", "accordion", "slides", "flip", "side_panel", "hint", "counter", "progress", "rating", "search", "trail",
] as const satisfies readonly DesignedKind[];

export type ReadyKind = (typeof READY)[number];

/** The kinds {@link newPart} makes, in the order a list offers them. */
export const READY_KINDS: readonly ReadyKind[] = READY;

export function isReadyKind(kind: string): kind is ReadyKind {
  return (READY as readonly string[]).includes(kind);
}

export function newPart(kind: ReadyKind, newId: () => string, t: Translate): DesignedPart {
  const id = newId();
  const words = [{ text: t("admin-design-new-text") }];
  const items = (count: number): PartItem[] => Array.from({ length: count }, (_, index) => ({ id: newId(), title: t("admin-design-new-item", { number: index + 1 }), parts: [] }));
  switch (kind) {
    case "heading":
      return { kind, id, level: 2, text: [{ text: t("admin-design-new-heading") }] };
    case "paragraph":
    case "quote":
      return { kind, id, text: words };
    case "button":
      return { kind, id, text: t("admin-design-new-button") };
    case "box":
    case "group":
      return { kind, id, parts: [] };
    case "columns":
      return { kind, id, columns: [{ parts: [] }, { parts: [] }] };
    case "list":
      return { kind, id, ordered: false, items: [words] };
    case "notice":
      return { kind, id, tone: "information", text: words };
    case "table":
      return { kind, id, header: true, rows: [0, 1].map(() => [0, 1].map(() => [...words])) };
    case "code":
      return { kind, id, text: "" };
    case "separator":
    case "spacer":
    case "search":
    case "trail":
      return { kind, id };
    case "tabs":
    case "slides":
      return { kind, id, label: t("admin-design-new-label"), items: items(2) };
    case "accordion":
      return { kind, id, level: 3, items: items(2) };
    case "flip": {
      const [front, back] = [items(1), items(1)];
      return { kind, id, turns: "sideways", items: [...front, ...back] as [PartItem, PartItem] };
    }
    case "side_panel":
      return { kind, id, button: t("admin-design-new-button"), side: "end", label: t("admin-design-new-label"), parts: [] };
    case "hint":
      return { kind, id, text: t("admin-design-new-text"), parts: [] };
    case "counter":
      return { kind, id, from: 0, to: 100_000 };
    case "progress":
      return { kind, id, value: 50_000, label: t("admin-design-new-label"), form: "bar" };
    case "rating":
      return { kind, id, value: 4_000, of: 5_000 };
  }
}
