/**
 * What the add list offers and how each is made: the ready kinds of `new-part.ts`, more that only
 * need words, the parts of packages, and those that ask first: a picture for its file, others for
 * what `inspector/content.ts` lists (a file, a listing, a menu, a place).
 */
import { DRAWN } from "../../components/parts/drawn";
import type { Translate } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";
import type { DesignedKind, DesignedPart, OfferedPart } from "../../types/design";
import { isAskedKind, type AskedKind } from "../inspector/content";
import { isReadyKind, newPart, READY_KINDS } from "../store/new-part";
import { KIND_NAMES } from "../store/words";

/** The kinds that ask for something before they are added. */
export type Asking = "image" | AskedKind;
type Made = { make: (newId: () => string, t: Translate) => DesignedPart } | { asks: Asking };

/** One entry of the list. */
export type Offer = Made & {
  /** Its name in the list of favourites: the kind, or plugin and piece. */
  key: string;
  kind: DesignedKind;
  group: Group;
  name: string;
  /** Other words it is found by. */
  words: string;
};

export type Group = "common" | "layout" | "text" | "media" | "inside" | "values" | "site" | "packages";

export const GROUPS: readonly { group: Group; name: string }[] = [
  { group: "common", name: messageId("admin-design-group-common") },
  { group: "layout", name: messageId("admin-design-group-layout") },
  { group: "text", name: messageId("admin-design-group-text") },
  { group: "media", name: messageId("admin-design-group-media") },
  { group: "inside", name: messageId("admin-design-group-inside") },
  { group: "values", name: messageId("admin-design-group-values") },
  { group: "site", name: messageId("admin-design-group-site") },
  { group: "packages", name: messageId("admin-design-group-packages") },
];

/** The kinds in the order of the list, each once: what most pages are made of comes first. */
const KINDS: readonly (readonly [DesignedKind, Group])[] = [
  ["heading", "common"],
  ["paragraph", "common"],
  ["image", "common"],
  ["button", "common"],
  ["box", "common"],
  ["columns", "common"],
  ["group", "layout"],
  ["spacer", "layout"],
  ["separator", "layout"],
  ["list", "text"],
  ["icon_list", "text"],
  ["quote", "text"],
  ["notice", "text"],
  ["table", "text"],
  ["code", "text"],
  ["shape_text", "text"],
  ["changing_text", "text"],
  ["gallery", "media"],
  ["video", "media"],
  ["audio", "media"],
  ["compare", "media"],
  ["icon", "media"],
  ["map", "media"],
  ["file", "media"],
  ["tabs", "inside"],
  ["accordion", "inside"],
  ["slides", "inside"],
  ["flip", "inside"],
  ["side_panel", "inside"],
  ["hint", "inside"],
  ["counter", "values"],
  ["progress", "values"],
  ["rating", "values"],
  ["countdown", "values"],
  ["chart", "values"],
  ["listing", "site"],
  ["menu", "site"],
  ["terms", "site"],
  ["embed", "site"],
  ["item", "site"],
  ["search", "site"],
  ["trail", "site"],
  ["site", "site"],
];

/** What people call these elsewhere, or look for them by. */
const WORDS: Partial<Record<DesignedKind, string>> = {
  heading: messageId("admin-design-words-heading"),
  paragraph: messageId("admin-design-words-paragraph"),
  image: messageId("admin-design-words-image"),
  button: messageId("admin-design-words-button"),
  box: messageId("admin-design-words-box"),
  columns: messageId("admin-design-words-columns"),
  spacer: messageId("admin-design-words-spacer"),
  separator: messageId("admin-design-words-separator"),
  list: messageId("admin-design-words-list"),
  icon_list: messageId("admin-design-words-icon-list"),
  quote: messageId("admin-design-words-quote"),
  notice: messageId("admin-design-words-notice"),
  accordion: messageId("admin-design-words-accordion"),
  gallery: messageId("admin-design-words-gallery"),
  video: messageId("admin-design-words-video"),
  audio: messageId("admin-design-words-audio"),
  compare: messageId("admin-design-words-compare"),
  map: messageId("admin-design-words-map"),
  file: messageId("admin-design-words-file"),
  listing: messageId("admin-design-words-listing"),
  menu: messageId("admin-design-words-menu"),
  terms: messageId("admin-design-words-terms"),
  slides: messageId("admin-design-words-slides"),
  hint: messageId("admin-design-words-hint"),
  side_panel: messageId("admin-design-words-side-panel"),
  rating: messageId("admin-design-words-rating"),
  chart: messageId("admin-design-words-chart"),
  trail: messageId("admin-design-words-trail"),
  site: messageId("admin-design-words-site"),
};

const DAY = 86_400_000;

/** Kinds beside the ready ones that stand on the page with sample words. */
function sample(kind: DesignedKind): ((newId: () => string, t: Translate) => DesignedPart) | null {
  if (isReadyKind(kind)) {
    return (newId, t) => newPart(kind, newId, t);
  }
  switch (kind) {
    case "icon_list":
      return (newId, t) => ({ kind, id: newId(), items: [1, 2].map((number) => ({ id: newId(), icon: { name: "check" }, text: [{ text: t("admin-design-new-item", { number }) }] })) });
    case "shape_text":
      return (newId, t) => ({ kind, id: newId(), text: t("admin-design-new-heading"), line: "wave" });
    case "changing_text":
      return (newId, t) => ({ kind, id: newId(), before: t("admin-design-new-before"), words: [t("admin-design-new-word", { number: 1 }), t("admin-design-new-word", { number: 2 })], how: "faded" });
    case "countdown":
      return (newId, t) => ({ kind, id: newId(), until: new Date(Math.ceil(Date.now() / DAY + 30) * DAY).toISOString().replace(/\.\d+/, ""), units: ["days", "hours", "minutes"], then: { text: [{ text: t("admin-design-new-text") }] } });
    case "chart":
      return (newId, t) => ({ kind, id: newId(), form: "bars", title: t("admin-design-new-label"), rows: [60_000, 40_000].map((value, index) => ({ label: t("admin-design-new-item", { number: index + 1 }), value })) });
    case "site":
      return (newId) => ({ kind, id: newId(), shows: "name", links_home: true });
    default:
      return null;
  }
}

/** Kinds this list can make, for the test that none is forgotten. */
export const LISTED: readonly DesignedKind[] = [...new Set([...READY_KINDS, ...KINDS.map(([kind]) => kind)])];

/** The kinds a site can offer, in the order of the list. */
export const OFFERED_KINDS: readonly DesignedKind[] = KINDS.flatMap(([kind]) => (DRAWN.includes(kind) ? [kind] : []));

/** The entries of the list for what the field offers, in the order of the list. */
export function offersOf(offered: readonly OfferedPart[], t: Translate): Offer[] {
  // What visitors would not be shown is not offered, whatever the field allows.
  const may = new Set(offered.map(({ kind }) => kind).filter((kind) => DRAWN.includes(kind)));
  const kinds = KINDS.flatMap(([kind, group]): Offer[] => {
    const make = sample(kind);
    const words = WORDS[kind];
    const base = { key: kind, kind, group, name: t(KIND_NAMES[kind]), words: words === undefined ? "" : t(words) };
    if (!may.has(kind)) {
      return [];
    }
    return kind === "image" || isAskedKind(kind) ? [{ ...base, asks: kind }] : make === null ? [] : [{ ...base, make }];
  });
  const pieces = offered.flatMap((part): Offer[] => {
    if (part.kind !== "piece") {
      return [];
    }
    const settings = Object.fromEntries(Object.entries(part.settings).flatMap(([key, { default: value }]) => (value === undefined || value === null ? [] : [[key, value]])));
    return [
      {
        key: `${part.plugin}/${part.name}`,
        kind: "piece",
        group: "packages",
        name: part.title,
        words: `${part.plugin_name} ${part.description}`,
        make: (newId) => ({ kind: "piece", id: newId(), plugin: part.plugin, name: part.name, settings }),
      },
    ];
  });
  return [...kinds, ...pieces];
}

const plain = (text: string) => text.toLocaleLowerCase().normalize("NFD").replace(/\p{M}/gu, "");

/** The entries `query` finds: those whose name begins with it first, then other names, then other words. */
export function searchOffers(offers: readonly Offer[], query: string): Offer[] {
  const wanted = plain(query).split(/\s+/).filter(Boolean);
  const [begin = ""] = wanted;
  const rank = ({ name, words }: Offer) => {
    const own = plain(name);
    return own.startsWith(begin) ? 0 : wanted.every((word) => own.includes(word)) ? 1 : wanted.every((word) => `${own} ${plain(words)}`.includes(word)) ? 2 : 3;
  };
  return offers
    .map((offer) => ({ offer, rank: wanted.every((word) => `${plain(offer.name)} ${plain(offer.words)}`.includes(word)) ? rank(offer) : 3 }))
    .filter((one) => one.rank < 3)
    .sort((a, b) => a.rank - b.rank)
    .map(({ offer }) => offer);
}
