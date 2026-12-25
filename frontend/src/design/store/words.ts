/** What parts, places and refusals are called, for labels and for what is spoken. */
import type { Translate } from "../../hooks/useMessages";
import { plainText } from "../../lib/composition";
import { messageId } from "../../lib/messages";
import type { Run } from "../../types/contract";
import type { DesignedKind, DesignedPart, DesignedRun, Place } from "../../types/design";
import type { Reason } from "./commands";
import { itemIds, siblingsAt, type DesignDocument } from "./document";

export const KIND_NAMES: Record<DesignedKind, string> = {
  paragraph: messageId("admin-design-kind-paragraph"),
  heading: messageId("admin-design-kind-heading"),
  list: messageId("admin-design-kind-list"),
  quote: messageId("admin-design-kind-quote"),
  code: messageId("admin-design-kind-code"),
  table: messageId("admin-design-kind-table"),
  image: messageId("admin-design-kind-image"),
  file: messageId("admin-design-kind-file"),
  embed: messageId("admin-design-kind-embed"),
  separator: messageId("admin-design-kind-separator"),
  group: messageId("admin-design-kind-group"),
  columns: messageId("admin-design-kind-columns"),
  box: messageId("admin-design-kind-box"),
  spacer: messageId("admin-design-kind-spacer"),
  button: messageId("admin-design-kind-button"),
  icon: messageId("admin-design-kind-icon"),
  icon_list: messageId("admin-design-kind-icon-list"),
  video: messageId("admin-design-kind-video"),
  audio: messageId("admin-design-kind-audio"),
  shape_text: messageId("admin-design-kind-shape-text"),
  notice: messageId("admin-design-kind-notice"),
  tabs: messageId("admin-design-kind-tabs"),
  accordion: messageId("admin-design-kind-accordion"),
  slides: messageId("admin-design-kind-slides"),
  flip: messageId("admin-design-kind-flip"),
  side_panel: messageId("admin-design-kind-side-panel"),
  hint: messageId("admin-design-kind-hint"),
  counter: messageId("admin-design-kind-counter"),
  progress: messageId("admin-design-kind-progress"),
  rating: messageId("admin-design-kind-rating"),
  countdown: messageId("admin-design-kind-countdown"),
  chart: messageId("admin-design-kind-chart"),
  gallery: messageId("admin-design-kind-gallery"),
  compare: messageId("admin-design-kind-compare"),
  map: messageId("admin-design-kind-map"),
  listing: messageId("admin-design-kind-listing"),
  menu: messageId("admin-design-kind-menu"),
  terms: messageId("admin-design-kind-terms"),
  search: messageId("admin-design-kind-search"),
  trail: messageId("admin-design-kind-trail"),
  site: messageId("admin-design-kind-site"),
  item: messageId("admin-design-kind-item"),
  piece: messageId("admin-design-kind-piece"),
  changing_text: messageId("admin-design-kind-changing-text"),
};

const REASONS: Record<Reason, string> = {
  missing: messageId("admin-design-reason-missing"),
  inside_itself: messageId("admin-design-reason-inside-itself"),
  holds_nothing: messageId("admin-design-reason-holds-nothing"),
  too_deep: messageId("admin-design-reason-too-deep"),
  too_many: messageId("admin-design-reason-too-many"),
  id_taken: messageId("admin-design-reason-id-taken"),
  other_part: messageId("admin-design-reason-other-part"),
  holds_parts: messageId("admin-design-reason-holds-parts"),
  follows: messageId("admin-design-reason-follows"),
  content_only: messageId("admin-design-reason-content-only"),
};

export function reasonText(t: Translate, reason: Reason): string {
  return t(REASONS[reason]);
}

/** The words a part shows, for telling it from others of its kind. */
export function wordsOf(part: DesignedPart): string {
  const runs = (text: readonly DesignedRun[]) => plainText(text as readonly Run[]);
  switch (part.kind) {
    case "paragraph":
    case "heading":
    case "quote":
    case "notice":
      return runs(part.text);
    case "list":
      return part.items.map(runs).join(", ");
    case "icon_list":
      return part.items.map((item) => runs(item.text)).join(", ");
    case "button":
    case "shape_text":
    case "code":
    case "hint":
      return part.text;
    case "image":
      return part.alt;
    case "group":
    case "side_panel":
    case "tabs":
    case "slides":
    case "progress":
    case "counter":
    case "rating":
      return part.label ?? "";
    case "video":
    case "audio":
    case "chart":
      return part.title;
    default:
      return "";
  }
}

/** The part's own name if it was given one, else its kind. */
export function shortName(t: Translate, doc: DesignDocument, id: string): string {
  const node = doc.nodes.get(id);
  return doc.entries.get(id)?.name ?? (node === undefined ? "" : t(KIND_NAMES[node.part.kind]));
}

/** The name with the first words of the part: "Heading “Fresh bread, daily”". */
export function fullName(t: Translate, doc: DesignDocument, id: string): string {
  const node = doc.nodes.get(id);
  const words = node === undefined ? "" : wordsOf(node.part).replace(/\s+/g, " ").trim();
  const name = shortName(t, doc, id);
  if (words === "" || words === name) {
    return name;
  }
  const chars = Array.from(words);
  return t("admin-design-name-with-words", { name, words: chars.length > 40 ? `${chars.slice(0, 40).join("")}…` : words });
}

/** The column or item a list of parts is in, without what holds it; `null` for a part with one list. */
export function insideName(t: Translate, doc: DesignDocument, parent: string, slot: number): string | null {
  const part = doc.nodes.get(parent)?.part;
  if (part?.kind === "columns") {
    return t("admin-design-column", { number: slot + 1 });
  }
  if (part === undefined || itemIds(part).length === 0 || !("items" in part)) {
    return null;
  }
  const item = part.items[slot];
  return typeof item === "object" && "title" in item ? item.title : String(slot + 1);
}

/** What a list of parts is called: the page, a box, "Tabs, Prices", "Columns, column 2". */
export function slotName(t: Translate, doc: DesignDocument, parent: string | null, slot: number): string {
  const node = parent === null ? undefined : doc.nodes.get(parent);
  if (parent === null || node === undefined) {
    return t("admin-design-the-page");
  }
  const name = shortName(t, doc, parent);
  if (node.part.kind === "columns") {
    return t("admin-design-slot-column", { name, number: slot + 1 });
  }
  const item = insideName(t, doc, parent, slot);
  return item === null ? name : t("admin-design-slot-item", { name, item });
}

/** "after Heading, in Opening, 3 of 4": the place of `count` parts among those that stay. */
export function placeText(t: Translate, doc: DesignDocument, place: Place, moving: readonly string[] = []): string {
  const staying = (siblingsAt(doc, place.parent, place.slot) ?? []).filter((id) => !moving.includes(id));
  const before = staying[place.index - 1];
  const where = { holder: slotName(t, doc, place.parent, place.slot), number: place.index + 1, count: staying.length + Math.max(1, moving.length) };
  return before === undefined ? t("admin-design-place-first", where) : t("admin-design-place-after", { ...where, before: shortName(t, doc, before) });
}

/** Where part `id` is, in the same words. */
export function whereText(t: Translate, doc: DesignDocument, id: string): string {
  const node = doc.nodes.get(id);
  if (node === undefined) {
    return "";
  }
  const list = siblingsAt(doc, node.parent, node.slot) ?? [];
  return t("admin-design-where", { holder: slotName(t, doc, node.parent, node.slot), number: list.indexOf(id) + 1, count: list.length });
}

const STEP_NAMES: Record<string, string> = {
  insert: messageId("admin-design-step-insert"),
  remove: messageId("admin-design-step-remove"),
  move: messageId("admin-design-step-move"),
  set_content: messageId("admin-design-step-content"),
  set_style: messageId("admin-design-step-style"),
  set_part: messageId("admin-design-step-part"),
  set_page: messageId("admin-design-step-page"),
  set_off: messageId("admin-design-step-off"),
  duplicate: messageId("admin-design-step-duplicate"),
  width: messageId("admin-design-step-width"),
  reorder: messageId("admin-design-step-reorder"),
  several_looks: messageId("admin-design-step-several-looks"),
  wrap: messageId("admin-design-step-wrap"),
  clear_look: messageId("admin-design-step-clear-look"),
  follow_shared: messageId("admin-design-step-follow-shared"),
  cut: messageId("admin-design-step-cut"),
  paste: messageId("admin-design-step-paste"),
  look: messageId("admin-design-step-look"),
  look_reset: messageId("admin-design-step-look-reset"),
  rename: messageId("admin-design-step-rename"),
  restore: messageId("admin-design-step-restore"),
  other_draft: messageId("admin-design-step-other-draft"),
  starter: messageId("admin-design-step-starter"),
};

/** The name of a step of the history. */
export function stepText(t: Translate, name: string): string {
  return t(Object.hasOwn(STEP_NAMES, name) ? (STEP_NAMES[name] ?? "") : messageId("admin-design-step-other"));
}
