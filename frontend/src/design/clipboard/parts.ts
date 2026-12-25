/**
 * Parts and looks copied in a designer, this one or another site's, as text
 * (docs/design/page-designer.md, section 6.5). What comes back from the clipboard is untrusted:
 * every value is read by the rules of its kind and written anew, so nothing the model does not
 * have can get in, whatever the text says. The server checks all of it again on saving.
 */
import { normalizeRuns } from "../../lib/composition";
import type { PieceSetting, PieceSettingField, Run } from "../../types/contract";
import type { AreaStyles, DesignedKind, DesignedPart, DesignedRun, Draws, IconChoice, LinePattern, LinkChoice, OfferedPart, PageDesign, PartConditions, PartDesign, PartEdge, PartItem, SiteStyles, SmallPicture } from "../../types/design";
import type { TextRules } from "../canvas/CanvasPart";
import { compilePart, TABLE } from "../compile/compile";
import { declaration, isName, isObject, own, type JsonObject, type Property } from "../compile/table";
import { mayMove } from "../inspector/groups";
import { MOST_LEVELS, MOST_PARTS } from "../store/commands";
import { CODE_BYTES, COLUMNS, cutBytes, cutChars, isReservedAnchor, ITEMS, LIST_ITEMS, mayLink, NAME_CHARS, ON_RING, SHORT_CHARS, tableLimit, TABLE_COLUMNS, TABLE_ROWS, withinLimits } from "./limits";
import { cleanText, type Report } from "./report";

/** What the designer puts on the clipboard, as text. `site` is the address it was copied at. */
export interface CopiedParts {
  corlith: "parts";
  version: 1;
  site: string;
  parts: DesignedPart[];
  design: Record<string, PartDesign>;
  /** The page's own settings, where all of it is kept (`design/own`). */
  page?: PageDesign;
}
export type Copied = CopiedParts | { corlith: "look"; version: 1; site: string; look: Pick<PartDesign, "shared" | "styles"> };

export interface PartRules {
  text: TextRules;
  newId: () => string;
  report: Report;
  origin: string;
  offered: readonly OfferedPart[];
  site: SiteStyles;
  mayOverlay: boolean;
  /** Anchor names in use on the page: each names one place. */
  anchors: ReadonlySet<string>;
  /** What the place of something this site does not have is called. */
  placeName: (kind: DesignedKind, words: string) => string;
}

/** Something the part cannot be without is not there, or not right. */
class Unusable extends Error {}
/** A file, an item or a list of another site: the part leaves an empty place. */
class Elsewhere extends Error {}

/** The keys of one object as they are asked for; the others are not known here. */
class Fields {
  private readonly from: JsonObject;
  private readonly asked = new Set<string>();
  private readonly report: Report;

  constructor(from: unknown, report: Report) {
    if (!isObject(from)) {
      throw new Unusable();
    }
    this.from = from;
    this.report = report;
  }

  raw(name: string): unknown {
    this.asked.add(name);
    return own(this.from, name);
  }

  /** What `read` makes of the value; without a good one the part cannot be. */
  needed<Value>(name: string, read: (value: unknown) => Value | undefined): Value {
    const value = read(this.raw(name));
    if (value === undefined) {
      throw new Unusable();
    }
    return value;
  }

  /** The same for what can be left out: a wrong value is left out, and counted. */
  maybe<Name extends string, Value>(name: Name, read: (value: unknown) => Value | undefined): Partial<Record<Name, Value>> {
    const given = this.raw(name);
    if (given === undefined || given === null) {
      return {};
    }
    const value = read(given);
    if (value === undefined) {
      this.report.add("settings");
      return {};
    }
    return { [name]: value } as Partial<Record<Name, Value>>;
  }

  /** Count the keys nobody asked for. */
  done(): void {
    this.report.add("settings", Object.keys(this.from).filter((name) => !this.asked.has(name)).length);
  }
}

const UUID = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;
const bool = (value: unknown) => (typeof value === "boolean" ? value : undefined);
const whole = (min: number, max: number) => (value: unknown) => (typeof value === "number" && Number.isSafeInteger(value) && value >= min && value <= max ? value : undefined);
const oneOf = <Word extends string>(...words: Word[]) => (value: unknown) => words.find((word) => word === value);
const matching = (pattern: RegExp) => (value: unknown) => (typeof value === "string" && pattern.test(value) ? value : undefined);
const identifier = matching(/^[a-z][a-z0-9_]{0,63}$/);
const uuid = matching(UUID);
const iconName = matching(/^[a-z0-9][a-z0-9_-]{0,63}$/);
const anchorName = matching(/^[a-z][a-z0-9_-]{0,63}$/);
const deviceName = (value: unknown) => (isName(value) ? value : undefined);
const level = (value: unknown) => ([1, 2, 3, 4, 5, 6] as const).find((one) => one === value);
const THOUSAND_MILLION_MILLION = 1_000_000_000_000_000;
const number = whole(-THOUSAND_MILLION_MILLION, THOUSAND_MILLION_MILLION);
const percent = whole(0, 100_000);
const moment = (value: unknown) => (typeof value === "string" && /^\d{4}-\d\d-\d\d[Tt ]\d\d:\d\d:\d\d(\.\d{1,9})?([Zz]|[+-]\d\d:\d\d)$/.test(value) && !Number.isNaN(Date.parse(value)) ? value : undefined);
const phone = (value: unknown) => (typeof value === "string" && value.length <= 40 && /^\+?[0-9 ().-]+$/.test(value) && /^\D*(\d\D*){3,20}$/.test(value) ? value : undefined);

/** All of `values` that `read` takes, if there are `min` to `max` of them and no other. */
const listOf = <Value>(read: (value: unknown) => Value | undefined, min: number, max: number) => (value: unknown): Value[] | undefined => {
  if (!Array.isArray(value) || value.length < min || value.length > max) {
    return undefined;
  }
  const out = value.map(read);
  return out.some((one) => one === undefined) || new Set(out.map((one) => JSON.stringify(one))).size !== out.length ? undefined : (out as Value[]);
};

const onlyYes = (value: unknown) => (value === true ? value : undefined);
/** The name of one of the core's own drawings. */
const drawingOf = (use: string) => (value: unknown) => TABLE.drawings[use]?.find((name) => name === value);
/** `read`, where what cannot be read is nothing and not the end of the part. */
const usable = <Value>(read: (value: unknown) => Value | undefined) => (value: unknown): Value | undefined => {
  try {
    return read(value);
  } catch (error) {
    if (error instanceof Unusable) {
      return undefined;
    }
    throw error;
  }
};

const FEW_LANGUAGES = listOf(matching(/^[a-z]{2,3}(-[a-zA-Z0-9]{1,8}){0,4}$/), 1, 50);

/** Whether all colours, fonts, sizes and type styles that `value` names are there on this site. */
function namesKnown(value: unknown, site: SiteStyles): boolean {
  if (Array.isArray(value)) {
    return value.every((one) => namesKnown(one, site));
  }
  if (!isObject(value)) {
    return true;
  }
  const name = own(value, "site");
  const size = own(value, "size");
  return (
    (name === undefined || site.colours.some((colour) => colour.name === name) || site.fonts.some((font) => font.name === name)) &&
    (typeof size !== "string" || site.sizes.some((one) => one.name === size) || ["size", "radius", "shadow"].some((scale) => Object.hasOwn(TABLE.scales[scale] ?? {}, size))) &&
    Object.values(value).every((one) => namesKnown(one, site))
  );
}

/** The layers of a background without films and slideshows that may not be there: all, the second of them, or a film that ends before it begins. */
function stillUnless(moves: boolean, layers: readonly unknown[]): unknown[] {
  let seen = !moves;
  return layers.filter((layer) => {
    const film = isObject(layer) ? own(layer, "film") : undefined;
    if (film === undefined && !(isObject(layer) && Object.hasOwn(layer, "slideshow"))) {
      return true;
    }
    if (seen || (isObject(film) && typeof film.end === "number" && film.end <= (typeof film.start === "number" ? film.start : 0))) {
      return false;
    }
    seen = true;
    return true;
  });
}

const TAKES = new Map(TABLE.properties.map((property) => [property.name, property]));

export class PartReader {
  private count = 0;
  private readonly anchors: Set<string>;
  readonly design = Object.create(null) as Record<string, PartDesign>;
  private readonly rules: PartRules;
  private readonly given: JsonObject;
  /** Copied at another address: its files and lists are not this site's. */
  private readonly foreign: boolean;

  constructor(rules: PartRules, design: unknown, site: unknown) {
    this.rules = rules;
    this.given = isObject(design) ? design : {};
    this.foreign = site !== rules.origin;
    this.anchors = new Set(rules.anchors);
  }

  // Values -------------------------------------------------------------------------------

  /** `text` as far as `cut` lets it, which is said when that is not all of it. */
  private whole(text: string, cut: (text: string) => string): string {
    const kept = cut(text);
    this.rules.report.add("cut", kept === text ? 0 : 1);
    return kept;
  }

  private readonly short = (value: unknown): string | undefined => {
    if (typeof value !== "string") {
      return undefined;
    }
    return this.whole(cleanText(value, this.rules.report), (text) => cutChars(text, SHORT_CHARS));
  };

  private readonly words = (value: unknown): string | undefined => {
    const text = this.short(value);
    return text === undefined || text.trim() === "" ? undefined : text;
  };

  private readonly runs = (value: unknown): DesignedRun[] | undefined => {
    if (!Array.isArray(value)) {
      return undefined;
    }
    const { report, text: rules } = this.rules;
    const out = value.flatMap((one): DesignedRun[] => {
      if (!isObject(one) || typeof own(one, "text") !== "string") {
        report.add("settings");
        return [];
      }
      const marks = Array.isArray(one.marks) ? (one.marks as unknown[]) : [];
      const kept = (["strong", "emphasis", "code"] as const).filter((mark) => marks.includes(mark) && rules.marks[mark]);
      report.add("marks", new Set(marks).size - kept.length + (own(one, "colour") === undefined ? 0 : 1));
      report.add("settings", Object.keys(one).filter((key) => !["text", "marks", "link", "colour"].includes(key)).length);
      const link = own(one, "link");
      const good = typeof link === "string" && mayLink(link, rules.links);
      report.add("links", link === undefined || good ? 0 : 1);
      return [{ text: cleanText(one.text as string, report), marks: kept, ...(good ? { link: link.trim() } : {}) }];
    });
    // More than one text can hold is not made by a designer.
    const [text = [], ...rest] = withinLimits(normalizeRuns(out as Run[]));
    report.add("cut", rest.length > 0 ? 1 : 0);
    return text;
  };

  private readonly icon = (value: unknown): IconChoice | undefined => {
    if (!isObject(value)) {
      return undefined;
    }
    const name = iconName(own(value, "name"));
    const set = own(value, "set");
    return name === undefined || (set !== undefined && iconName(set) === undefined) ? undefined : { ...(set === undefined ? {} : { set: set as string }), name };
  };

  private readonly link = (value: unknown): LinkChoice | undefined => {
    const { report, text: rules } = this.rules;
    const target = this.linkTarget(value, rules);
    if (target === undefined || !isObject(value)) {
      report.add("links");
      return undefined;
    }
    const newTab = bool(own(value, "new_tab"));
    const rel = listOf(oneOf("nofollow", "sponsored"), 0, 2)(own(value, "rel"));
    return { ...target, ...(newTab === undefined ? {} : { new_tab: newTab }), ...(rel === undefined ? {} : { rel }) };
  };

  private linkTarget(value: unknown, rules: TextRules): LinkChoice | undefined {
    if (!isObject(value)) {
      return undefined;
    }
    const targets = ["path", "web", "email", "phone", "anchor", "file", "item"].filter((name) => own(value, name) !== undefined && own(value, name) !== null);
    const [kind] = targets;
    const to = kind === undefined ? undefined : value[kind];
    if (targets.length !== 1) {
      return undefined;
    }
    const fine = (href: string) => mayLink(href, rules.links) && href === href.trim();
    switch (kind) {
      case "path":
        return typeof to === "string" && to.startsWith("/") && fine(to) ? { path: to } : undefined;
      case "web":
        return typeof to === "string" && /^https?:\/\//i.test(to) && fine(to) ? { web: to } : undefined;
      case "email":
        return typeof to === "string" && !/[?:]/.test(to) && fine(`mailto:${to}`) ? { email: to } : undefined;
      case "phone": {
        const good = phone(to);
        return good === undefined ? undefined : { phone: good };
      }
      case "anchor": {
        const good = anchorName(to);
        return good === undefined ? undefined : { anchor: good };
      }
      case "file": {
        const good = this.foreign ? undefined : uuid(to);
        return good === undefined ? undefined : { file: good };
      }
      default: {
        const type = isObject(to) ? identifier(own(to, "entity_type")) : undefined;
        const id = isObject(to) ? uuid(own(to, "id")) : undefined;
        return this.foreign || type === undefined || id === undefined ? undefined : { item: { entity_type: type, id } };
      }
    }
  }

  /** A link is counted as one when it is left out, not as a setting. */
  private linked(from: Fields): { link?: LinkChoice } {
    const given = from.raw("link");
    const link = given === undefined || given === null ? undefined : this.link(given);
    return link === undefined ? {} : { link };
  }

  /** The id of something only one site has. */
  private here(value: unknown, read: (value: unknown) => string | undefined): string {
    const id = read(value);
    if (id === undefined) {
      throw new Unusable();
    }
    if (this.foreign) {
      throw new Elsewhere();
    }
    return id;
  }

  /** A picture a part can do without. */
  private maybeFile<Name extends string>(from: Fields, name: Name): Partial<Record<Name, string>> {
    const given = from.raw(name);
    const id = this.foreign ? undefined : uuid(given);
    if (given !== undefined && given !== null && id === undefined) {
      this.rules.report.add("pictures");
    }
    return id === undefined ? {} : ({ [name]: id } as Partial<Record<Name, string>>);
  }

  private parts(value: unknown, depth: number): DesignedPart[] {
    return Array.isArray(value) ? value.flatMap((part) => this.part(part, depth)) : [];
  }

  private items(value: unknown, depth: number, min: number, max: number, open: boolean): (PartItem & { open?: boolean; picture?: string })[] {
    const { report, newId } = this.rules;
    if (!Array.isArray(value)) {
      throw new Unusable();
    }
    const out = value.slice(0, max).map((one) => {
      const from = new Fields(one, report);
      from.raw("id");
      const item = {
        id: newId(),
        title: from.needed("title", this.words),
        ...from.maybe("icon", this.icon),
        ...(open ? { ...from.maybe("open", bool), ...from.maybe("picture", uuid) } : {}),
        parts: this.parts(from.raw("parts"), depth + 1),
      };
      from.done();
      return item;
    });
    report.add("parts", value.length - out.length);
    if (out.length < min) {
      throw new Unusable();
    }
    return out;
  }

  // Parts --------------------------------------------------------------------------------

  /** `value` as a part with a new id; nothing when it cannot be one, which is counted. */
  part(value: unknown, depth = 1): DesignedPart[] {
    const { report, newId, offered, placeName } = this.rules;
    // One level and one part too many are kept: the page then says why it does not take them.
    if (this.count > MOST_PARTS || depth > MOST_LEVELS + 1) {
      return [];
    }
    this.count += 1;
    const kind = isObject(value) ? own(value, "kind") : undefined;
    const known = offered.find((one) => one.kind === kind && (one.kind !== "piece" || (isObject(value) && one.plugin === own(value, "plugin") && one.name === own(value, "name"))));
    if (known === undefined || !isObject(value)) {
      report.add("parts");
      return [];
    }
    const old = own(value, "id");
    const entry = typeof old === "string" ? own(this.given, old) : undefined;
    const conditions = isObject(entry) ? own(entry, "conditions") : undefined;
    const kept = conditions === undefined ? undefined : this.conditions(conditions);
    if (conditions !== undefined && kept === undefined) {
      // Who may see it cannot be told: showing it to everybody would be worse than leaving it out.
      report.add("parts");
      return [];
    }
    const id = newId();
    const before = new Set(Object.keys(this.design));
    try {
      const from = new Fields(value, report);
      from.raw("kind");
      from.raw("id");
      const part = this.content(known.kind, id, from, depth, known);
      from.done();
      const design = isObject(entry) ? this.entry(entry, known.kind) : {};
      if (kept !== undefined) {
        design.conditions = kept;
      }
      if (Object.keys(design).length > 0) {
        this.design[id] = design;
      }
      return [part];
    } catch (error) {
      if (!(error instanceof Unusable) && !(error instanceof Elsewhere)) {
        throw error;
      }
      // What was read inside it goes with it.
      for (const made of Object.keys(this.design)) {
        if (!before.has(made)) {
          // eslint-disable-next-line @typescript-eslint/no-dynamic-delete -- an object without a prototype, keyed by id.
          delete this.design[made];
        }
      }
      if (error instanceof Unusable || !offered.some((one) => one.kind === "box")) {
        report.add("parts");
        return [];
      }
      report.add("places");
      const words = this.short(own(value, "alt") ?? own(value, "title") ?? own(value, "description")) ?? "";
      this.design[id] = { name: cutChars(placeName(known.kind, words), NAME_CHARS), ...(kept === undefined ? {} : { conditions: kept }) };
      return [{ kind: "box", id, parts: [] }];
    }
  }

  /** A second picture: for a screen this site has, narrower than the widest. */
  private readonly small = (value: unknown): SmallPicture | undefined => {
    const one = new Fields(value, this.rules.report);
    const read = { file: one.needed("file", uuid), on: one.needed("on", (name) => this.rules.site.devices.find((device) => device.name === name && device.max !== undefined)?.name) };
    one.done();
    return read;
  };

  private readonly draws = (value: unknown): Draws | undefined => {
    const one = new Fields(value, this.rules.report);
    const read = { when: one.needed("when", oneOf("seen", "load", "hover", "scroll")), ...one.maybe("time", whole(100, tableLimit("motion_ms"))), ...one.maybe("again", bool), ...one.maybe("filled", oneOf("before", "after")) };
    one.done();
    return read;
  };

  /** A number of slides for each of some screens. */
  private readonly perDevice = (value: unknown): Record<string, number> | undefined => {
    const read = (isObject(value) ? Object.entries(value) : []).flatMap(([device, given]) => {
      const [name, number] = [deviceName(device), whole(1, 6)(given)];
      return name === undefined || number === undefined ? [] : [[name, number] as const];
    });
    return read.length === 0 ? undefined : Object.fromEntries(read);
  };

  private content(kind: DesignedKind, id: string, from: Fields, depth: number, offer: OfferedPart): DesignedPart {
    const { report } = this.rules;
    const inside = () => this.parts(from.raw("parts"), depth + 1);
    const file = (name: string) => this.here(from.raw(name), uuid);
    switch (kind) {
      case "paragraph":
        return { kind, id, text: from.needed("text", this.runs) };
      case "heading":
        return { kind, id, level: from.needed("level", whole(0, 6)), text: from.needed("text", this.runs), ...this.linked(from) };
      case "list":
        return { kind, id, ordered: bool(from.raw("ordered")) ?? false, items: from.needed("items", (value) => (Array.isArray(value) && value.length > 0 && value.length <= LIST_ITEMS ? value.map((item) => this.runs(item) ?? []) : undefined)), ...from.maybe("icon", this.icon) };
      case "icon_list":
        return {
          kind,
          id,
          items: from.needed("items", (value) =>
            Array.isArray(value) && value.length > 0 && value.length <= ITEMS
              ? value.map((one) => {
                  const entry = new Fields(one, report);
                  entry.raw("id");
                  const read = { id: this.rules.newId(), ...entry.maybe("icon", this.icon), text: entry.needed("text", this.runs) };
                  entry.done();
                  return read;
                })
              : undefined,
          ),
        };
      case "quote":
        return { kind, id, text: from.needed("text", this.runs), ...from.maybe("citation", this.short) };
      case "code":
        return { kind, id, text: from.needed("text", (value) => (typeof value === "string" ? this.whole(cleanText(value, report, { tabs: true }), (text) => cutBytes(text, CODE_BYTES)) : undefined)), ...from.maybe("language", identifier), ...from.maybe("file_name", this.short), ...from.maybe("numbers", bool), ...from.maybe("copies", bool) };
      case "separator":
        return { kind, id, ...from.maybe("text", this.words), ...from.maybe("icon", this.icon) };
      case "spacer":
        return { kind, id };
      case "trail":
        return { kind, id, ...from.maybe("between", this.icon), ...from.maybe("icon", this.icon) };
      case "image":
        return { kind, id, file: file("file"), alt: this.short(from.raw("alt")) ?? "", ...from.maybe("caption", this.runs), ...this.linked(from), ...from.maybe("opens_large", bool), ...from.maybe("small", usable(this.small)) };
      case "file":
        return { kind, id, file: file("file"), ...from.maybe("description", this.short) };
      case "embed":
        return { kind, id, entity_type: from.needed("entity_type", identifier), item: file("item") };
      case "table": {
        const rows = from.needed("rows", (value) => (Array.isArray(value) && value.length > 0 && value.length <= TABLE_ROWS && value.every((row) => Array.isArray(row) && row.length > 0 && row.length <= TABLE_COLUMNS) ? (value as unknown[][]) : undefined));
        return { kind, id, header: bool(from.raw("header")) ?? false, rows: rows.map((row) => row.map((cell) => this.runs(cell) ?? [])) };
      }
      case "columns": {
        const columns = from.needed("columns", (value) => (Array.isArray(value) && value.length >= 2 && value.length <= COLUMNS ? (value as unknown[]) : undefined));
        return {
          kind,
          id,
          columns: columns.map((column) => {
            const one = new Fields(column, report);
            const parts = this.parts(one.raw("parts"), depth + 1);
            one.done();
            return { parts };
          }),
        };
      }
      case "group":
        return { kind, id, ...from.maybe("label", this.short), parts: inside() };
      case "box":
        return { kind, id, parts: inside(), ...this.linked(from) };
      case "button":
        return { kind, id, text: from.needed("text", this.words), ...this.linked(from), ...from.maybe("icon", this.icon), ...from.maybe("icon_after", bool), ...from.maybe("second_text", this.short) };
      case "icon":
        return { kind, id, icon: from.needed("icon", this.icon), ...from.maybe("alt", this.short), ...this.linked(from), ...from.maybe("draws", usable(this.draws)) };
      case "video": {
        const source = from.raw("source");
        const outside = isObject(source) ? oneOf("youtube", "vimeo", "dailymotion")(own(source, "outside")) : undefined;
        const code = isObject(source) ? matching(/^[A-Za-z0-9_-]{1,64}$/)(own(source, "code")) : undefined;
        const shown = outside !== undefined && code !== undefined ? { outside, code } : { file: this.here(isObject(source) ? own(source, "file") : undefined, uuid) };
        const start = from.maybe("start", whole(0, 86_400));
        return {
          kind,
          id,
          source: shown,
          title: from.needed("title", this.words),
          ...this.maybeFile(from, "picture"),
          ...this.maybeFile(from, "captions"),
          ...from.maybe("loop", bool),
          ...from.maybe("muted", bool),
          ...from.maybe("plays_itself", (value) => (outside !== undefined && value === true ? undefined : bool(value))),
          ...from.maybe("opens_large", bool),
          ...from.maybe("corner", (value) => (value === true && (outside !== undefined || from.raw("opens_large") === true) ? undefined : bool(value))),
          ...start,
          ...from.maybe("end", whole((start.start ?? 0) + 1, 86_400)),
        };
      }
      case "audio":
        return { kind, id, file: file("file"), title: from.needed("title", this.words) };
      case "shape_text":
        return { kind, id, text: from.needed("text", this.words), line: from.needed("line", oneOf("wave", "arc", "circle", "straight", "oval", "spiral")), ...from.maybe("start", percent), ...from.maybe("reversed", bool), ...this.linked(from) };
      case "notice":
        return { kind, id, tone: from.needed("tone", oneOf("information", "success", "warning", "error")), ...from.maybe("title", this.short), text: from.needed("text", this.runs), ...from.maybe("closes", bool) };
      case "tabs":
{
        const items = this.items(from.raw("items"), depth, 1, ITEMS, false);
        const ring = from.maybe("ring", (value) => (value === true && items.length > ON_RING ? undefined : bool(value)));
        return { kind, id, label: from.needed("label", this.words), items, ...ring, ...(ring.ring === true ? {} : { ...from.maybe("at_side", bool), ...from.maybe("folds_on", deviceName) }) };
      }
      case "accordion":
        return { kind, id, items: this.items(from.raw("items"), depth, 1, ITEMS, true), level: level(from.raw("level")) ?? null, ...from.maybe("one_open", bool), ...from.maybe("questions", bool), ...from.maybe("strips", bool) };
      case "slides":
        return { kind, id, label: from.needed("label", this.words), items: this.items(from.raw("items"), depth, 1, ITEMS, false), ...from.maybe("arrows", bool), ...from.maybe("dots", bool), ...from.maybe("loop", bool), ...from.maybe("plays_every", whole(tableLimit("slide_ms_min"), tableLimit("slide_ms_max"))), ...from.maybe("across", whole(1, 6)), ...from.maybe("across_on", this.perDevice) };
      case "flip":
        return { kind, id, items: this.items(from.raw("items"), depth, 2, 2, false) as [PartItem, PartItem], turns: from.needed("turns", oneOf("sideways", "upwards")) };
      case "side_panel":
        return { kind, id, button: from.needed("button", this.words), ...from.maybe("icon", this.icon), side: from.needed("side", oneOf("start", "end")), label: from.needed("label", this.words), parts: inside() };
      case "hint":
        return { kind, id, text: from.needed("text", this.words), parts: inside() };
      case "counter":
        return { kind, id, from: from.needed("from", number), to: from.needed("to", number), ...from.maybe("decimals", whole(0, 3)), ...from.maybe("before", this.short), ...from.maybe("after", this.short), ...from.maybe("label", this.short), ...from.maybe("time", whole(0, 10_000)) };
      case "progress":
        return { kind, id, value: from.needed("value", percent), label: from.needed("label", this.words), form: from.needed("form", oneOf("bar", "ring", "half_ring")) };
      case "rating": {
        const of = from.needed("of", whole(1000, 10_000));
        return { kind, id, value: from.needed("value", whole(0, of)), of, ...from.maybe("icon", this.icon), ...from.maybe("label", this.short) };
      }
      case "countdown": {
        const then = from.raw("then");
        const after = !isObject(then) || Object.keys(then).length !== 1 ? undefined : own(then, "hide") === true ? { hide: true as const } : own(then, "link") !== undefined ? this.link(own(then, "link")) : this.runs(own(then, "text"));
        return {
          kind,
          id,
          until: from.needed("until", moment),
          units: from.needed("units", listOf(oneOf("days", "hours", "minutes", "seconds"), 1, 4)),
          then: after === undefined ? { hide: true } : Array.isArray(after) ? { text: after } : "hide" in after ? after : { link: after },
        };
      }
      case "chart":
        return {
          kind,
          id,
          form: from.needed("form", oneOf("pie", "ring", "bars")),
          title: from.needed("title", this.words),
          rows: from.needed("rows", (value) =>
            Array.isArray(value) && value.length > 0 && value.length <= ITEMS
              ? value.map((one) => {
                  const row = new Fields(one, report);
                  const read = { label: row.needed("label", this.words), value: row.needed("value", whole(0, THOUSAND_MILLION_MILLION)), ...row.maybe("colour", (colour) => (this.value("text_colour", colour) ? (colour as { hex: string }) : undefined)) };
                  row.done();
                  return read;
                })
              : undefined,
          ),
        };
      case "gallery":
        return {
          kind,
          id,
          items: from.needed("items", (value) =>
            Array.isArray(value) && value.length > 0 && value.length <= ITEMS
              ? value.map((one) => {
                  const picture = new Fields(one, report);
                  picture.raw("id");
                  const read = { id: this.rules.newId(), file: this.here(picture.raw("file"), uuid), alt: this.short(picture.raw("alt")) ?? "", ...picture.maybe("caption", this.runs), ...picture.maybe("groups", listOf(this.words, 0, 20)) };
                  picture.done();
                  return read;
                })
              : undefined,
          ),
          ...from.maybe("opens_large", bool),
          ...from.maybe("at_first", whole(1, 50)),
        };
      case "compare": {
        const side = (value: unknown) => {
          const one = new Fields(value, report);
          const read = { file: this.here(one.raw("file"), uuid), alt: this.short(one.raw("alt")) ?? "", label: one.needed("label", this.words) };
          one.done();
          return read;
        };
        return { kind, id, before: side(from.raw("before")), after: side(from.raw("after")), ...from.maybe("start", percent) };
      }
      case "map":
        return {
          kind,
          id,
          places: from.needed("places", (value) =>
            Array.isArray(value) && value.length > 0 && value.length <= ITEMS
              ? value.map((one) => {
                  const place = new Fields(one, report);
                  const read = { name: place.needed("name", this.words), latitude: place.needed("latitude", whole(-90_000_000, 90_000_000)), longitude: place.needed("longitude", whole(-180_000_000, 180_000_000)), ...place.maybe("text", this.short) };
                  place.done();
                  return read;
                })
              : undefined,
          ),
          zoom: from.needed("zoom", whole(tableLimit("zoom_min"), tableLimit("zoom_max"))),
        };
      case "listing": {
        const layout = from.maybe("layout", oneOf("list", "cards", "timeline", "ticker"));
        // What moves past has no pages to turn: there it is a setting that does not exist.
        const pages = layout.layout === "ticker" ? {} : from.maybe("pages", oneOf("numbered", "more"));
        return { kind, id, listing: this.here(from.raw("listing"), identifier), ...from.maybe("limit", whole(1, 50)), ...layout, ...from.maybe("across", whole(1, 6)), ...from.maybe("shows", listOf(oneOf("picture", "title", "date", "author", "text", "more"), 1, 6)), ...pages, ...from.maybe("empty", this.short) };
      }
      case "menu":
        return { kind, id, menu: this.here(from.raw("menu"), identifier), ...from.maybe("down", bool), ...from.maybe("button_on", deviceName), ...from.maybe("marked", oneOf("line", "filled")) };
      case "terms":
        return { kind, id, vocabulary: this.here(from.raw("vocabulary"), identifier), ...from.maybe("counts", bool) };
      case "search":
        return { kind, id, ...from.maybe("label", this.short), ...from.maybe("behind_icon", bool) };
      case "site":
        return { kind, id, shows: from.needed("shows", oneOf("logo", "name", "slogan")), ...from.maybe("links_home", bool) };
      case "item":
        return { kind, id, field: from.needed("field", identifier), ...from.maybe("level", level) };
      case "piece": {
        if (offer.kind !== "piece") {
          throw new Unusable();
        }
        from.raw("plugin");
        from.raw("name");
        const given = from.raw("settings");
        const settings = Object.create(null) as Record<string, PieceSetting>;
        for (const [key, field] of Object.entries(offer.settings)) {
          const value = isObject(given) ? own(given, key) : undefined;
          const clean = value === undefined ? undefined : this.setting(value, field);
          if (clean !== undefined) {
            settings[key] = clean;
          } else if (value !== undefined) {
            report.add("settings");
          }
        }
        report.add("settings", isObject(given) ? Object.keys(given).filter((key) => !Object.hasOwn(offer.settings, key)).length : 0);
        if (JSON.stringify(settings).length > (tableLimit("piece_settings_bytes")) / 4) {
          throw new Unusable();
        }
        return { kind, id, plugin: offer.plugin, name: offer.name, settings };
      }
      case "changing_text":
        return { kind, id, ...from.maybe("before", this.short), words: from.needed("words", (value) => (Array.isArray(value) && value.length > 0 && value.length <= ITEMS ? value.map((word) => this.words(word) ?? "…") : undefined)), ...from.maybe("after", this.short), how: from.needed("how", oneOf("typed", "faded", "slid")), ...from.maybe("level", level), ...from.maybe("loop", bool) };
    }
  }

  /** A setting of a piece by its declared type. */
  private setting(value: unknown, { type, options }: PieceSettingField): PieceSetting | undefined {
    const words = (one: unknown) => (typeof one === "string" ? cleanText(one, this.rules.report) : undefined);
    switch (type) {
      case "string":
      case "text":
      case "look":
        return words(value);
      case "integer":
        return typeof value === "number" && Number.isSafeInteger(value) ? value : undefined;
      case "number":
        return typeof value === "number" && Number.isFinite(value) ? value : undefined;
      case "boolean":
        return bool(value);
      case "choice":
        return options?.find((choice) => choice === value);
      case "list": {
        const items = Array.isArray(value) ? value.map(words) : [];
        return items.length > 0 && items.every((item) => item !== undefined) ? items : undefined;
      }
      // A secret is typed where it is kept, never carried along.
      case "secret":
        return undefined;
    }
  }

  // Looks --------------------------------------------------------------------------------

  /** Whether `value` is one of `name`'s, as the compiler that makes the page's styles sees it. */
  private value(name: string, value: unknown): boolean {
    const property = TAKES.get(name);
    if (property === undefined) {
      return false;
    }
    try {
      declaration(TABLE, property, value);
    } catch {
      return false;
    }
    return namesKnown(value, this.rules.site);
  }

  /** Whether this person may use the value: lying over the page needs a permission. */
  private allowed({ permission }: Property, value: unknown): boolean {
    return this.rules.mayOverlay || permission === undefined || (typeof permission === "object" && !(typeof value === "string" && Object.hasOwn(permission, value)));
  }

  /** `moves`: whether a film or a slideshow may be behind it. */
  private look(given: unknown, takes: readonly string[], state: string | null, moves: boolean): JsonObject {
    const { report, site } = this.rules;
    const out: JsonObject = {};
    if (!isObject(given)) {
      report.add("settings");
      return out;
    }
    for (const [name, value] of Object.entries(given)) {
      if (name === "at" && state !== null) {
        continue;
      }
      const property = TAKES.get(name);
      let taken = value;
      if (name === "background" && this.foreign && Array.isArray(value)) {
        const layers = value.filter((layer) => !isObject(layer) || !["picture", "film", "slideshow"].some((form) => Object.hasOwn(layer, form)));
        report.add("pictures", value.length - layers.length);
        if (layers.length === 0) {
          continue;
        }
        taken = layers;
      }
      if (name === "background" && Array.isArray(taken)) {
        const layers = stillUnless(moves, taken);
        report.add("settings", taken.length - layers.length);
        if (layers.length === 0 && taken.length > 0) {
          continue;
        }
        taken = layers;
      }
      const typeKnown = name !== "type" || site.type_styles.some((style) => style.name === value) || (typeof value === "string" && Object.hasOwn(TABLE.scales.type ?? {}, value));
      if (property?.for.some((group) => takes.includes(group)) === true && !(state !== null && property.states === false) && !(state === "focus" && property.focus === false) && this.allowed(property, taken) && typeKnown && this.value(name, taken)) {
        out[name] = taken;
      } else {
        report.add("settings");
      }
    }
    return out;
  }

  /** The styles of one area of `kind`, as far as that area takes them. */
  private area(given: unknown, takes: readonly string[], moves: boolean): AreaStyles {
    const { report, site } = this.rules;
    const out: JsonObject = {};
    if (!isObject(given)) {
      report.add("settings");
      return out;
    }
    const at = (value: unknown, state: string | null) => {
      const devices: JsonObject = {};
      for (const [device, look] of Object.entries(isObject(value) ? value : {})) {
        if (site.devices.some(({ name }) => name === device)) {
          devices[device] = this.look(look, takes, state, false);
        } else {
          report.add("settings");
        }
      }
      return devices;
    };
    for (const [key, value] of Object.entries(given)) {
      if (key === "base") {
        out.base = this.look(value, takes, null, moves);
      } else if (key === "at") {
        out.at = at(value, null);
      } else if (["hover", "focus", "active", "selected"].includes(key)) {
        const devices = isObject(value) && own(value, "at") !== undefined ? { at: at(value.at, key) } : {};
        out[key] = { ...this.look(value, takes, key, false), ...devices };
      } else {
        report.add("settings");
      }
    }
    return out;
  }

  /** Shared styles and looks for a part of `kind`. */
  looksFor(given: JsonObject, kind: DesignedKind): Pick<PartDesign, "shared" | "styles"> {
    const { report, site } = this.rules;
    const out: Pick<PartDesign, "shared" | "styles"> = {};
    const shared = own(given, "shared");
    if (Array.isArray(shared)) {
      const names = [...new Set(shared)].filter((name): name is string => site.shared.some((style) => style.name === name)).slice(0, tableLimit("shared"));
      report.add("settings", new Set(shared).size - names.length);
      if (names.length > 0) {
        out.shared = names;
      }
    }
    const styles = own(given, "styles");
    const areas = TABLE.kinds[kind] ?? {};
    for (const [area, value] of Object.entries(isObject(styles) ? styles : {})) {
      const takes = own(areas, area);
      if (takes === undefined) {
        report.add("settings");
        continue;
      }
      out.styles = { ...out.styles, [area]: this.area(value, takes, area === "self" && mayMove(kind)) };
    }
    if (out.styles !== undefined) {
      try {
        compilePart({ styles: out.styles }, site.devices);
      } catch {
        // Each value is right by itself; together they are refused.
        delete out.styles;
        report.add("settings");
      }
    }
    return out;
  }

  private conditions(given: unknown): PartConditions | undefined {
    if (!isObject(given)) {
      return undefined;
    }
    const readers: Record<keyof PartConditions, (value: unknown) => unknown> = { signed_in: bool, roles: listOf(identifier, 1, 50), languages: FEW_LANGUAGES, from: moment, until: moment };
    const names = Object.keys(given);
    if (names.length === 0 || !names.every((name) => own(readers, name)?.(given[name]) !== undefined)) {
      return undefined;
    }
    const { from, until } = given as { from?: string; until?: string };
    return from !== undefined && until !== undefined && Date.parse(until) <= Date.parse(from) ? undefined : Object.fromEntries(names.map((name) => [name, given[name]]));
  }

  private entry(given: JsonObject, kind: DesignedKind): PartDesign {
    const { report } = this.rules;
    const from = new Fields(given, report);
    from.raw("conditions");
    const devices = listOf(deviceName, 0, (tableLimit("devices")) + 1);
    const motion = from.maybe("motion", (value) => {
      if (!isObject(value)) {
        return undefined;
      }
      const one = new Fields(value, report);
      const name = deviceName(one.raw("name"));
      const when = oneOf("seen", "load")(one.raw("when"));
      const time = whole(0, tableLimit("motion_ms"));
      const read = { ...one.maybe("time", time), ...one.maybe("delay", time), ...one.maybe("each", whole(0, tableLimit("motion_each_ms"))), ...one.maybe("not_on", devices) };
      one.done();
      return name === undefined || when === undefined ? undefined : { name, when, ...read };
    });
    const scroll = from.maybe("scroll", usable((value) => {
      const one = new Fields(value, report);
      const read = { ...one.maybe("follows", drawingOf("follows")), ...one.maybe("leaves", drawingOf("leaves")), ...one.maybe("strength", whole(1, 3)), ...one.maybe("not_on", devices) };
      one.done();
      return read.follows === undefined && read.leaves === undefined ? undefined : read;
    }));
    const loads = kind !== "image" ? {} : from.maybe("loads", oneOf("first", "late"));
    // A drawing is one of the table's, on a kind that takes it: elsewhere it is a setting that does not exist.
    const pattern = kind !== "separator" ? {} : from.maybe("pattern", usable((value) => {
      const one = new Fields(value, report);
      const read = { name: one.needed("name", drawingOf("patterns")) as LinePattern["name"], height: one.needed("height", whole(tableLimit("pattern_height_min"), tableLimit("pattern_height_max"))), weight: one.needed("weight", whole(1, tableLimit("pattern_weight_max"))) };
      one.done();
      return read;
    }));
    const edge = (value: unknown): PartEdge | undefined => {
      const one = new Fields(value, report);
      const read = { shape: one.needed("shape", drawingOf("edges")) as PartEdge["shape"], ...one.maybe("turned", onlyYes), ...one.maybe("inverted", onlyYes), ...one.maybe("in_front", onlyYes) };
      one.done();
      return read;
    };
    const edges = kind !== "box" && kind !== "group" ? {} : from.maybe("edges", usable((value) => {
      const one = new Fields(value, report);
      const read = { ...one.maybe("top", usable(edge)), ...one.maybe("bottom", usable(edge)) };
      one.done();
      return Object.keys(read).length === 0 ? undefined : read;
    }));
    const anchor = anchorName(from.raw("anchor"));
    const free = anchor !== undefined && !isReservedAnchor(anchor) && !this.anchors.has(anchor);
    if (free) {
      this.anchors.add(anchor);
    }
    const look = this.looksFor({ shared: from.raw("shared"), styles: from.raw("styles") }, kind);
    const out: PartDesign = {
      ...from.maybe("name", (value) => {
        const name = this.words(value);
        return name === undefined ? undefined : this.whole(name, (text) => cutChars(text, NAME_CHARS));
      }),
      ...(free ? { anchor } : {}),
      ...from.maybe("element", oneOf("div", "section", "header", "footer", "article", "aside", "nav", "main")),
      ...from.maybe("label", this.short),
      ...from.maybe("hide_on", devices),
      ...motion,
      ...scroll,
      ...from.maybe("tilts", onlyYes),
      ...loads,
      ...pattern,
      ...edges,
      ...look,
    };
    from.done();
    return out;
  }
}

/** What a text of the clipboard is, if a designer wrote it. */
export type Envelope = { kind: "parts"; parts: unknown[]; design: unknown; site: unknown } | { kind: "look"; look: JsonObject; site: unknown } | { kind: "newer" } | null;

export function openEnvelope(text: string): Envelope {
  // Nothing else is parsed: other JSON is words like any other.
  if (!/^\s*\{\s*"corlith"\s*:/.test(text)) {
    return null;
  }
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return null;
  }
  if (!isObject(value)) {
    return null;
  }
  const { corlith, version, site } = value;
  if ((corlith === "parts" || corlith === "look") && version !== 1) {
    return { kind: "newer" };
  }
  if (corlith === "parts" && Array.isArray(value.parts)) {
    return { kind: "parts", parts: value.parts, design: own(value, "design"), site };
  }
  return corlith === "look" && isObject(value.look) ? { kind: "look", look: value.look, site } : null;
}
