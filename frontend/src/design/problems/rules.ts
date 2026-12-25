/**
 * What is wrong with a page, or may be, as far as the page itself tells (docs/design/
 * page-designer.md, 4.6 and 7). Each finding names its part and has a message that says how to
 * put it right. Contrast, which needs the page as it is drawn, is in `contrast.ts`.
 */
import { messageId } from "../../lib/messages";
import type { DesignedPart, DesignedRun, LinkChoice, OfferedPart, ShownLive, ShownTerm, SiteStyles } from "../../types/design";
import { isLive, keyOf } from "../canvas/live";
import { MOST_DESIGNED_BYTES, tableLimit } from "../clipboard/limits";
import { compile, Refusal, TABLE } from "../compile/compile";
import { MOST_PARTS } from "../store/commands";
import { inOrderOfPage, storedForm, type DesignDocument, type PartNode } from "../store/document";

/**
 * `error`: somebody cannot use the page, or it cannot be saved. `warning`: it works, and worse
 * than it should. `note`: it may well be meant.
 */
export type Weight = "error" | "warning" | "note";

const RULES = {
  picture_words: ["error", messageId("admin-design-problem-picture-words"), messageId("admin-design-fix-picture-words")],
  picture_name: ["warning", messageId("admin-design-problem-picture-name"), messageId("admin-design-fix-picture-words")],
  icon_link: ["error", messageId("admin-design-problem-icon-link"), messageId("admin-design-fix-icon-link")],
  contrast: ["error", messageId("admin-design-problem-contrast"), messageId("admin-design-fix-contrast")],
  contrast_unknown: ["note", messageId("admin-design-problem-contrast-unknown"), messageId("admin-design-fix-contrast-unknown")],
  heading_skipped: ["warning", messageId("admin-design-problem-heading-skipped"), messageId("admin-design-fix-heading-skipped")],
  heading_first: ["warning", messageId("admin-design-problem-heading-first"), messageId("admin-design-fix-heading-first")],
  heading_main: ["warning", messageId("admin-design-problem-heading-main"), messageId("admin-design-fix-heading-main")],
  heading_empty: ["error", messageId("admin-design-problem-heading-empty"), messageId("admin-design-fix-heading-empty")],
  link_nowhere: ["error", messageId("admin-design-problem-link-nowhere"), messageId("admin-design-fix-link-nowhere")],
  link_wordless: ["error", messageId("admin-design-problem-link-wordless"), messageId("admin-design-fix-link-wordless")],
  link_anchor: ["error", messageId("admin-design-problem-link-anchor"), messageId("admin-design-fix-link-anchor")],
  empty_words: ["warning", messageId("admin-design-problem-empty-words"), messageId("admin-design-fix-empty-words")],
  empty_box: ["warning", messageId("admin-design-problem-empty-box"), messageId("admin-design-fix-empty-box")],
  empty_panel: ["warning", messageId("admin-design-problem-empty-panel"), messageId("admin-design-fix-empty-panel")],
  piece_gone: ["error", messageId("admin-design-problem-piece-gone"), messageId("admin-design-fix-piece-gone")],
  table_head: ["warning", messageId("admin-design-problem-table-head"), messageId("admin-design-fix-table-head")],
  captions: ["warning", messageId("admin-design-problem-captions"), messageId("admin-design-fix-captions")],
  film_picture: ["warning", messageId("admin-design-problem-film-picture"), messageId("admin-design-fix-film-picture")],
  too_many_entries: ["warning", messageId("admin-design-problem-too-many-entries"), messageId("admin-design-fix-too-many-entries")],
  too_many_counts: ["warning", messageId("admin-design-problem-too-many-counts"), messageId("admin-design-fix-too-many-counts")],
  small_gone: ["warning", messageId("admin-design-problem-small-gone"), messageId("admin-design-fix-small-gone")],
  loads_first: ["note", messageId("admin-design-problem-loads-first"), messageId("admin-design-fix-loads-first")],
  anchor_twice: ["error", messageId("admin-design-problem-anchor-twice"), messageId("admin-design-fix-anchor-twice")],
  look_refused: ["error", messageId("admin-design-problem-look-refused"), messageId("admin-design-fix-look-refused")],
  order: ["warning", messageId("admin-design-problem-order"), messageId("admin-design-fix-order")],
  hidden_device: ["note", messageId("admin-design-problem-hidden-device"), messageId("admin-design-fix-hidden-device")],
  hidden_everywhere: ["warning", messageId("admin-design-problem-hidden-everywhere"), messageId("admin-design-fix-hidden-everywhere")],
  too_large: ["error", messageId("admin-design-problem-too-large"), messageId("admin-design-fix-too-large")],
  nearly_large: ["warning", messageId("admin-design-problem-nearly-large"), messageId("admin-design-fix-too-large")],
} as const satisfies Record<string, readonly [Weight, string, string]>;

export type Rule = keyof typeof RULES;

export interface Problem {
  rule: Rule;
  /** The part it is about; `null` is the page. */
  part: string | null;
  /** What the messages name: levels, a ratio, words. */
  args?: Record<string, string | number>;
}

export const weightOf = ({ rule }: Problem): Weight => RULES[rule][0];
/** The messages of a rule: what is wrong, and how to put it right. */
export const messagesOf = ({ rule }: Problem): { what: string; how: string } => ({ what: RULES[rule][1], how: RULES[rule][2] });

export const isBlank = (text: string | undefined) => (text ?? "").trim() === "";
const saysNothing = (runs: readonly DesignedRun[]) => runs.every((run) => isBlank(run.text));

/** A file's name, as cameras and computers give it, says nothing about what is to be seen. */
const FILE_NAME = /^(?:[\w-]*\.(?:jpe?g|png|gif|webp|avif|svg|heic|tiff?)|(?:img|dsc|dscn|image|picture|photo|screenshot|bild|foto)[\s_-]*\d+)$/i;

/** All the texts of a part that may have links. */
function textsIn(part: DesignedPart): (readonly DesignedRun[])[] {
  switch (part.kind) {
    case "paragraph":
    case "heading":
    case "quote":
    case "notice":
      return [part.text];
    case "list":
      return part.items;
    case "icon_list":
      return part.items.map(({ text }) => text);
    case "table":
      return part.rows.flat();
    case "image":
      return part.caption === undefined ? [] : [part.caption];
    case "gallery":
      return part.items.flatMap(({ caption }) => (caption === undefined ? [] : [caption]));
    default:
      return [];
  }
}

/** The level a part has as a heading; `null` when it is none. */
function headingLevel(part: DesignedPart): number | null {
  switch (part.kind) {
    case "heading":
      return part.level === 0 ? null : part.level;
    case "accordion":
    case "item":
    case "changing_text":
      return part.level ?? null;
    default:
      return null;
  }
}

function pictures(part: DesignedPart): string[] {
  switch (part.kind) {
    case "image":
      return [part.alt];
    case "gallery":
      return part.items.map(({ alt }) => alt);
    case "compare":
      return [part.before.alt, part.after.alt];
    default:
      return [];
  }
}

export interface ProblemRules {
  site: Pick<SiteStyles, "devices">;
  offered: readonly OfferedPart[];
}

const devicesOf = (site: ProblemRules["site"]) => (site.devices.length === 0 ? TABLE.devices : site.devices);

/** The problems of one part by itself. */
function ofPart(node: PartNode, doc: DesignDocument, { site, offered }: ProblemRules, anchors: ReadonlySet<string>): Problem[] {
  const { id, part, slots } = node;
  const entry = doc.entries.get(id);
  const out: Problem[] = [];
  const add = (rule: Rule, args?: Problem["args"]) => {
    if (!out.some((one) => one.rule === rule)) {
      out.push({ rule, part: id, ...(args === undefined ? {} : { args }) });
    }
  };
  for (const alt of pictures(part)) {
    if (isBlank(alt)) {
      add("picture_words");
    } else if (FILE_NAME.test(alt.trim())) {
      add("picture_name", { words: alt.trim() });
    }
  }
  const leadsTo = (link: LinkChoice | undefined) => {
    if (link !== undefined && "anchor" in link && !anchors.has(link.anchor)) {
      add("link_anchor", { name: link.anchor });
    }
  };
  if ("link" in part) {
    leadsTo(part.link);
  }
  for (const run of textsIn(part).flat()) {
    if (run.link === undefined) {
      continue;
    }
    if (isBlank(run.text)) {
      add("link_wordless");
    }
    if (run.link === "" || run.link === "#") {
      add("link_nowhere");
    } else if (run.link.startsWith("#")) {
      leadsTo({ anchor: run.link.slice(1) });
    }
  }
  switch (part.kind) {
    case "button":
      if (isBlank(part.text)) {
        add("link_wordless");
      }
      if (part.link === undefined) {
        add("link_nowhere");
      }
      break;
    case "icon":
      if (part.link !== undefined && isBlank(part.alt)) {
        add("icon_link");
      }
      break;
    case "heading":
      if (saysNothing(part.text)) {
        add("heading_empty");
      }
      break;
    case "paragraph":
    case "quote":
    case "notice":
      if (saysNothing(part.text)) {
        add("empty_words");
      }
      break;
    case "list":
      if (part.items.some(saysNothing)) {
        add("empty_words");
      }
      break;
    case "icon_list":
      if (part.items.some(({ text }) => saysNothing(text))) {
        add("empty_words");
      }
      break;
    case "code":
      if (isBlank(part.text)) {
        add("empty_words");
      }
      break;
    case "table":
      if (part.rows.flat().every(saysNothing)) {
        add("empty_words");
      } else if (!part.header && part.rows.length > 1) {
        add("table_head");
      }
      break;
    case "video":
      if ("file" in part.source && part.captions === undefined && part.muted !== true) {
        add("captions");
      }
      break;
    case "piece":
      if (!offered.some((one) => one.kind === "piece" && one.plugin === part.plugin && one.name === part.name)) {
        add("piece_gone", { package: part.plugin });
      }
      break;
    default:
  }
  if (slots.length > 0 && slots.every((ids) => ids.length === 0) && part.kind !== "piece") {
    add("empty_box");
  } else if (slots.some((ids) => ids.length === 0) && part.kind !== "columns" && "items" in part) {
    const at = slots.findIndex((ids) => ids.length === 0);
    const item = part.items[at];
    add("empty_panel", { name: typeof item === "object" && "title" in item ? item.title : String(at + 1) });
  }
  const hidden = entry?.hide_on ?? [];
  if (hidden.length > 0) {
    const all = ["wide", ...devicesOf(site).map(({ name }) => name)];
    add(all.every((name) => hidden.includes(name)) ? "hidden_everywhere" : "hidden_device");
  }
  if (part.kind === "image" && part.small !== undefined) {
    const { on } = part.small;
    if (!devicesOf(site).some(({ name, max }) => name === on && max !== undefined)) {
      add("small_gone", { name: on });
    }
  }
  const self = entry?.styles?.self;
  if (self?.base?.background?.some((layer) => "film" in layer && layer.film.picture === undefined) === true) {
    add("film_picture");
  }
  if ([self?.base, ...Object.values(self?.at ?? {})].some((look) => look?.order !== undefined || look?.layout === "row_reverse" || look?.layout === "column_reverse")) {
    add("order");
  }
  return out;
}

/** Headings in the order they are read, under the page's own title, which is the main one unless the design hides it: then one of the parts may be. */
function ofHeadings(doc: DesignDocument, ids: readonly string[]): Problem[] {
  const out: Problem[] = [];
  let before = 1;
  let first = true;
  let mayBeMain = doc.page?.hide_title === true;
  for (const id of ids) {
    const part = doc.nodes.get(id)?.part;
    const level = part === undefined ? null : headingLevel(part);
    if (level === null) {
      continue;
    }
    if (level === 1 && mayBeMain) {
      mayBeMain = false;
    } else if (level === 1) {
      out.push({ rule: "heading_main", part: id });
    } else if (level > before + 1) {
      out.push({ rule: first ? "heading_first" : "heading_skipped", part: id, args: { level, before, wanted: before + 1 } });
    }
    before = level;
    first = false;
  }
  return out;
}

/** What is asked for first is only sooner when little is. */
const FIRST_AT_ONCE = 2;
const ofLoading = (doc: DesignDocument, ids: readonly string[]): Problem[] =>
  ids
    .filter((id) => doc.nodes.get(id)?.part.kind === "image" && doc.entries.get(id)?.loads === "first")
    .slice(FIRST_AT_ONCE)
    .map((part) => ({ rule: "loads_first", part }));

/** What is too much for the page as a whole, or nearly. */
function ofWeight(doc: DesignDocument, { site }: ProblemRules): Problem[] {
  const value = storedForm(doc);
  const bytes = new TextEncoder().encode(JSON.stringify(value)).length;
  const measures: { what: string; now: number; most: number }[] = [
    { what: "parts", now: doc.nodes.size, most: MOST_PARTS },
    { what: "bytes", now: bytes, most: MOST_DESIGNED_BYTES },
  ];
  if (!doc.follows) {
    try {
      const { css } = compile(value.design ?? { version: 1 }, devicesOf(site));
      measures.push({ what: "looks", now: css.length, most: tableLimit("sheet_bytes") });
    } catch (error) {
      if (!(error instanceof Refusal)) {
        throw error;
      }
      // The part whose look it is has a finding of its own.
    }
  }
  return measures.flatMap(({ what, now, most }): Problem[] => {
    const args = { what, share: Math.round((100 * now) / most) };
    return now > most ? [{ rule: "too_large", part: null, args }] : now > 0.8 * most ? [{ rule: "nearly_large", part: null, args }] : [];
  });
}

function ofLooks(doc: DesignDocument, { site }: ProblemRules): Problem[] {
  const anchors = new Set<string>();
  return [...doc.entries].flatMap(([id, entry]): Problem[] => {
    const out: Problem[] = [];
    if (entry.anchor !== undefined) {
      if (anchors.has(entry.anchor)) {
        out.push({ rule: "anchor_twice", part: id, args: { name: entry.anchor } });
      }
      anchors.add(entry.anchor);
    }
    if (entry.styles !== undefined) {
      try {
        compile({ version: 1, parts: { [id]: { styles: entry.styles } } }, devicesOf(site));
      } catch (error) {
        if (!(error instanceof Refusal)) {
          throw error;
        }
        out.push({ rule: "look_refused", part: id });
      }
    }
    return out;
  });
}

const ORDER: readonly Weight[] = ["error", "warning", "note"];

/** `problems` by weight, those of one weight in the order of the page. */
export function sorted(doc: DesignDocument, problems: readonly Problem[]): Problem[] {
  const at = new Map(inOrderOfPage(doc).map((id, index) => [id, index]));
  const place = ({ part }: Problem) => (part === null ? -1 : (at.get(part) ?? at.size));
  return [...problems].sort((a, b) => ORDER.indexOf(weightOf(a)) - ORDER.indexOf(weightOf(b)) || place(a) - place(b));
}

/** Everything the document itself tells. */
/** What one page shows of listings, and how many terms it counts for (`MAX_ENTRIES` and `MAX_COUNTED` of `design/live.rs`). */
export const MOST_ENTRIES = 200;
export const MOST_COUNTED = 200;

const howMany = (terms: readonly ShownTerm[]): number => terms.reduce((sum, term) => sum + 1 + howMany(term.terms ?? []), 0);

/**
 * The listings and terms of which visitors see less than was chosen, because the page has reached
 * what one page shows: the server goes through them in this order too. `shown` is what a part shows
 * by itself, once that is known.
 */
export function overBudget(doc: DesignDocument, shown: (key: string) => ShownLive | null | undefined): Problem[] {
  const out: Problem[] = [];
  const counted = new Set<string>();
  let entries = MOST_ENTRIES;
  let counts = MOST_COUNTED;
  for (const id of inOrderOfPage(doc)) {
    const part = doc.nodes.get(id)?.part;
    if (part === undefined || !isLive(part)) {
      continue;
    }
    const live = shown(keyOf(part));
    if (live?.part === "listing") {
      const all = live.found.items.length;
      if (all > entries) {
        out.push({ rule: "too_many_entries", part: id, args: { most: MOST_ENTRIES, shown: entries, all } });
      }
      entries = Math.max(0, entries - all);
    } else if (live?.part === "terms" && part.kind === "terms" && part.counts === true && !counted.has(part.vocabulary)) {
      const all = howMany(live.terms);
      if (all > counts) {
        out.push({ rule: "too_many_counts", part: id, args: { most: MOST_COUNTED } });
      } else {
        counted.add(part.vocabulary);
        counts -= all;
      }
    }
  }
  return out;
}

export function problemsOf(doc: DesignDocument, rules: ProblemRules): Problem[] {
  const ids = inOrderOfPage(doc);
  const anchors = new Set([...doc.entries.values()].flatMap(({ anchor }) => anchor ?? []));
  const parts = ids.flatMap((id) => {
    const node = doc.nodes.get(id);
    return node === undefined ? [] : ofPart(node, doc, rules, anchors);
  });
  return sorted(doc, [...parts, ...ofHeadings(doc, ids), ...ofLoading(doc, ids), ...ofLooks(doc, rules), ...ofWeight(doc, rules)]);
}

