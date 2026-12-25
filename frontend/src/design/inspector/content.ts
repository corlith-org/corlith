/**
 * What the settings of a part's content are, beside the text that is edited on the page itself:
 * fields by kind.
 */
import { ON_RING } from "../clipboard/limits";
import type { DesignedKind, DesignedPart, HeadingLevel } from "../../types/design";
import type { Amount } from "../controls/amounts";
import type { FileUse } from "../library/files";
import type { NamedKind } from "../library/pages";

interface Base {
  key: string;
  /** Left out of the part when it is empty; otherwise an empty text is kept. */
  optional?: boolean;
}
export type ContentField =
  | (Base & { type: "text" | "long" | "words" })
  | (Base & { type: "yes" })
  | (Base & { type: "link" })
  /** Where nothing need be chosen, that is a choice too, called `<key>-usual`. */
  | (Base & { type: "choice"; choices: readonly string[] })
  /** One of the site's screens, or none. */
  | (Base & { type: "device" })
  /** What entries of a listing show, in the order chosen. */
  | (Base & { type: "shows" })
  | (Base & { type: "level"; none: boolean })
  | (Base & { type: "number"; amount: Amount })
  | (Base & { type: "file"; use: FileUse })
  | (Base & { type: "name"; from: NamedKind })
  /** The pictures of a gallery, the two that are compared, places, rows of a chart, a video, and what a countdown shows. */
  | (Base & { type: "icon" | "item" | "moment" | "pictures" | "side" | "places" | "rows" | "cells" | "entries" | "source" | "units" | "then" | "small" | "draws" | "screens" });

const whole = (least: number, most: number, sign = "", factor = 1, step = 1): Amount => ({ factor, sign, step, least, most, from: least, to: most });
const text = (key: string, optional = false): ContentField => ({ type: "text", key, optional });
const yes = (key: string): ContentField => ({ type: "yes", key });
const choice = (key: string, ...choices: string[]): ContentField => ({ type: "choice", key, choices });
const perhaps = (key: string, ...choices: string[]): ContentField => ({ type: "choice", key, choices, optional: true });
const number = (key: string, amount: Amount, optional = true): ContentField => ({ type: "number", key, amount, optional });
const LINK: ContentField = { type: "link", key: "link", optional: true };
const file = (key: string, use: FileUse, optional = false): ContentField => ({ type: "file", key, use, optional });
const named = (key: string, from: NamedKind): ContentField => ({ type: "name", key, from });
const only = (key: string, type: "item" | "moment" | "pictures" | "side" | "places" | "rows" | "cells" | "entries" | "source" | "units" | "then" | "small" | "draws" | "screens"): ContentField => ({ type, key, optional: ["small", "draws", "screens"].includes(type) });
const ICON: ContentField = { type: "icon", key: "icon", optional: true };
const SHARE = whole(0, 100, "%", 1000);
const VALUE: Amount = { factor: 1000, sign: "", step: 1, least: -1_000_000_000, most: 1_000_000_000, from: 0, to: 1000 };

const FIELDS: Partial<Record<DesignedKind, readonly ContentField[]>> = {
  heading: [{ type: "level", key: "level", none: true }, LINK],
  list: [yes("ordered"), ICON],
  icon_list: [only("items", "entries")],
  separator: [text("text", true), ICON],
  quote: [text("citation", true)],
  code: [{ type: "long", key: "text" }, text("language", true), text("file_name", true), yes("numbers"), yes("copies")],
  table: [yes("header"), only("rows", "cells")],
  image: [file("file", "image"), text("alt"), LINK, yes("opens_large"), only("small", "small")],
  file: [file("file", "any"), text("description", true)],
  embed: [only("item", "item")],
  group: [text("label", true)],
  box: [LINK],
  button: [text("text"), LINK, ICON, yes("icon_after"), text("second_text", true)],
  icon: [{ ...ICON, optional: false }, text("alt", true), LINK, only("draws", "draws")],
  video: [only("source", "source"), text("title"), file("picture", "image", true), file("captions", "captions", true), yes("opens_large"), yes("loop"), yes("muted"), yes("plays_itself"), yes("corner"), number("start", whole(0, 86_400, "s")), number("end", whole(0, 86_400, "s"))],
  audio: [file("file", "audio"), text("title")],
  shape_text: [text("text"), choice("line", "wave", "arc", "circle", "straight", "oval", "spiral"), number("start", SHARE), yes("reversed"), LINK],
  notice: [choice("tone", "information", "success", "warning", "error"), text("title", true), yes("closes")],
  tabs: [text("label"), yes("at_side"), yes("ring"), { type: "device", key: "folds_on", optional: true }],
  accordion: [{ type: "level", key: "level", none: true }, yes("strips"), yes("one_open"), yes("questions")],
  slides: [text("label"), number("across", whole(1, 6)), only("across_on", "screens"), yes("arrows"), yes("dots"), yes("loop"), number("plays_every", whole(2, 60, "s", 1000))],
  flip: [choice("turns", "sideways", "upwards")],
  side_panel: [text("button"), ICON, text("label"), choice("side", "start", "end")],
  hint: [text("text")],
  counter: [number("from", VALUE, false), number("to", VALUE, false), number("decimals", whole(0, 3)), text("before", true), text("after", true), text("label", true), number("time", whole(0, 10, "s", 1000, 0.1))],
  progress: [text("label"), number("value", SHARE, false), choice("form", "bar", "ring", "half_ring")],
  rating: [number("value", whole(0, 10, "", 1000, 0.5), false), number("of", whole(1, 10, "", 1000), false), ICON, text("label", true)],
  countdown: [only("until", "moment"), only("units", "units"), only("then", "then")],
  chart: [text("title"), choice("form", "pie", "ring", "bars"), only("rows", "rows")],
  gallery: [only("items", "pictures"), yes("opens_large"), number("at_first", whole(1, 50))],
  compare: [only("before", "side"), only("after", "side"), number("start", SHARE)],
  map: [only("places", "places"), number("zoom", whole(1, 20), false)],
  listing: [named("listing", "listings"), perhaps("layout", "list", "cards", "timeline", "ticker"), number("across", whole(1, 6)), { type: "shows", key: "shows", optional: true }, number("limit", whole(1, 50)), perhaps("pages", "numbered", "more"), text("empty", true)],
  menu: [named("menu", "menus"), yes("down"), perhaps("marked", "line", "filled"), { type: "device", key: "button_on", optional: true }],
  terms: [named("vocabulary", "terms"), yes("counts")],
  item: [named("field", "fields"), { type: "level", key: "level", none: true }],
  trail: [{ type: "icon", key: "between", optional: true }, ICON],
  search: [text("label", true), yes("behind_icon")],
  site: [choice("shows", "logo", "name", "slogan"), yes("links_home")],
  changing_text: [text("before", true), { type: "words", key: "words" }, text("after", true), choice("how", "typed", "faded", "slid"), yes("loop"), { type: "level", key: "level", none: true }],
};

export const contentFields = (kind: DesignedKind): readonly ContentField[] => FIELDS[kind] ?? [];

/** The fields that do something as the part is now: a video of another site never plays by itself. */
export function fieldsFor(part: DesignedPart): readonly ContentField[] {
  const fields = contentFields(part.kind);
  if (part.kind === "listing") {
    return fields.filter(({ key }) => (key !== "across" || part.layout === "cards") && (key !== "pages" || part.layout !== "ticker"));
  }
  // Of strips one is open anyway.
  if (part.kind === "accordion" && part.strips === true) {
    return fields.filter(({ key }) => key !== "one_open");
  }
  if (part.kind === "video") {
    return fields.filter(({ key }) => ("outside" in part.source ? key !== "plays_itself" && key !== "captions" && key !== "corner" : key !== "corner" || part.opens_large !== true));
  }
  if (part.kind === "tabs") {
    return fields.filter(({ key }) => (part.ring === true ? key !== "at_side" && key !== "folds_on" : key !== "ring" || part.items.length <= ON_RING));
  }
  return fields;
}

/** What must be chosen before a new part of a kind can stand on the page; the others are made as they are. */
const ASKED: Partial<Record<DesignedKind, readonly string[]>> = {
  file: ["file"],
  embed: ["item"],
  icon: ["icon"],
  video: ["source", "title"],
  audio: ["file", "title"],
  gallery: ["items"],
  compare: ["before", "after"],
  map: ["places"],
  listing: ["listing"],
  menu: ["menu"],
  terms: ["vocabulary"],
  item: ["field"],
};
export type AskedKind = "file" | "embed" | "icon" | "video" | "audio" | "gallery" | "compare" | "map" | "listing" | "menu" | "terms" | "item";
export const isAskedKind = (kind: DesignedKind): kind is AskedKind => ASKED[kind] !== undefined;
export const askedFields = (kind: AskedKind): ContentField[] => contentFields(kind).filter(({ key }) => ASKED[kind]?.includes(key));

const blank = (words: string | undefined) => (words ?? "").trim() === "";

/** The asked fields of `part` that still have no answer the server would take. */
export function unanswered(part: DesignedPart): string[] {
  const missing: string[] = [];
  const need = (key: string, answered: boolean) => {
    if (!answered) {
      missing.push(key);
    }
  };
  const side = (key: string, { file: chosen, alt, label }: { file: string; alt: string; label: string }) => { need(key, chosen !== "" && !blank(alt) && !blank(label)); };
  switch (part.kind) {
    case "file":
      need("file", part.file !== "");
      break;
    case "embed":
      need("item", part.item !== "");
      break;
    case "video":
      need("source", "outside" in part.source || part.source.file !== "");
      need("title", !blank(part.title));
      break;
    case "audio":
      need("file", part.file !== "");
      need("title", !blank(part.title));
      break;
    case "gallery":
      need("items", part.items.length > 0 && part.items.every(({ alt }) => !blank(alt)));
      break;
    case "compare":
      side("before", part.before);
      side("after", part.after);
      break;
    case "map":
      need("places", part.places.length > 0 && part.places.every(({ name, latitude, longitude }) => !blank(name) && (latitude !== 0 || longitude !== 0)));
      break;
    case "listing":
      need("listing", part.listing !== "");
      break;
    case "menu":
      need("menu", part.menu !== "");
      break;
    case "terms":
      need("vocabulary", part.vocabulary !== "");
      break;
    case "item":
      need("field", part.field !== "");
      break;
    default:
  }
  return missing;
}

/** A part of an asked kind before anything is chosen: never put on the page as it is. */
export function unansweredPart(kind: AskedKind, id: string, words: { before: string; after: string }): DesignedPart {
  switch (kind) {
    case "file":
      return { kind, id, file: "" };
    case "embed":
      return { kind, id, entity_type: "content", item: "" };
    case "icon":
      return { kind, id, icon: { name: "star" } };
    case "video":
      return { kind, id, source: { file: "" }, title: "" };
    case "audio":
      return { kind, id, file: "", title: "" };
    case "gallery":
      return { kind, id, items: [], opens_large: true };
    case "compare":
      return { kind, id, before: { file: "", alt: "", label: words.before }, after: { file: "", alt: "", label: words.after } };
    case "map":
      return { kind, id, places: [{ name: "", latitude: 0, longitude: 0 }], zoom: 14 };
    case "listing":
      return { kind, id, listing: "" };
    case "menu":
      // On a phone behind a button, which most menus want.
      return { kind, id, menu: "", button_on: "phone" };
    case "terms":
      return { kind, id, vocabulary: "" };
    case "item":
      return { kind, id, field: "" };
  }
}

export const contentValue = (part: DesignedPart, key: string): unknown => (part as unknown as Record<string, unknown>)[key];

/** `part` with another value; an optional one that is empty is left out. */
export function withContent(part: DesignedPart, { key, optional = false }: Base, value: unknown): DesignedPart {
  const next: Record<string, unknown> = { ...part };
  if (value === undefined || (optional && value === "")) {
    Reflect.deleteProperty(next, key);
  } else {
    next[key] = value;
  }
  // The server refuses a video of another site that is to play by itself.
  if (key === "source" && typeof value === "object" && value !== null && "outside" in value) {
    Reflect.deleteProperty(next, "plays_itself");
    Reflect.deleteProperty(next, "corner");
  }
  // What opens large does not play on the page, and titles on a ring are nowhere else.
  if (key === "opens_large" && value === true) {
    Reflect.deleteProperty(next, "corner");
  }
  if (key === "ring" && value === true) {
    Reflect.deleteProperty(next, "at_side");
    Reflect.deleteProperty(next, "folds_on");
  }
  // And pages to turn in what moves past.
  if (key === "layout" && value === "ticker") {
    Reflect.deleteProperty(next, "pages");
  }
  return next as unknown as DesignedPart;
}

/** Levels a part may have; 0 is the look without the meaning (`null` for the titles of an accordion). */
export const LEVELS: readonly HeadingLevel[] = [1, 2, 3, 4, 5, 6];

// Links --------------------------------------------------------------------------------------

export const LINK_KINDS = ["path", "web", "email", "phone", "anchor"] as const;
export type LinkKind = (typeof LINK_KINDS)[number];

/** Whether the address is one the server takes; it has the last word. */
export function linkIsWhole(kind: LinkKind, address: string): boolean {
  switch (kind) {
    case "path":
      return /^\/(?!\/)\S*$/.test(address);
    case "web":
      return /^https?:\/\/[^\s/]+\.?[^\s]*$/.test(address);
    case "email":
      return /^[^\s@?:]+@[^\s@?:]+$/.test(address);
    case "phone":
      return /^\+?[\d ().-]{3,40}$/.test(address) && address.replace(/\D/g, "").length >= 3;
    case "anchor":
      return isAnchor(address);
  }
}

export const isAnchor = (name: string) => /^[a-z][a-z0-9_-]{0,63}$/.test(name);
