/**
 * Formatted text from elsewhere (a word processor, a spreadsheet, a web page, another site) as
 * parts (docs/design/page-designer.md, section 6.5). The markup is parsed into a document that
 * runs nothing, loads nothing and is never shown; what is made of it is built here, from a fixed
 * list of elements and from words alone. All else is left out, and counted.
 *
 * Hostile markup can name a field `childNodes` or `getAttribute` and so hide the form around it:
 * everything is read through the prototypes' own accessors.
 */
import { normalizeRuns, plainText } from "../../lib/composition";
import type { Mark, Run } from "../../types/contract";
import type { DesignedPart, DesignedRun } from "../../types/design";
import type { TextRules } from "../canvas/CanvasPart";
import { CODE_BYTES, cutBytes, LIST_ITEMS, mayLink, TABLE_COLUMNS, withinLimits } from "./limits";
import { cleanText, type Report } from "./report";
import { paragraphs, tables } from "./text";

export interface ReadingRules {
  text: TextRules;
  newId: () => string;
  report: Report;
  /** This site's own address: links to it become paths. */
  origin: string;
}

function accessor<Owner extends object, Name extends keyof Owner>(owner: Owner, name: Name): (of: Owner) => Owner[Name] {
  const property = Object.getOwnPropertyDescriptor(owner, name);
  return (of) => property?.get?.call(of) as Owner[Name];
}

const childrenOf = accessor(Node.prototype, "childNodes");
const typeOf = accessor(Node.prototype, "nodeType");
const textOf = accessor(Node.prototype, "textContent");
/** The words of an element or a text; only a document has none. */
const wordsOf = (node: Node): string => textOf(node) ?? "";
const nameOf = accessor(Element.prototype, "localName");
const spaceOf = accessor(Element.prototype, "namespaceURI");
const attributesOf = accessor(Element.prototype, "attributes");
const attribute = (element: Element, name: string): string => Element.prototype.getAttribute.call(element, name) ?? "";
const has = (element: Element, name: string): boolean => Element.prototype.hasAttribute.call(element, name);

/** What an element is called; "" for a text or a comment. */
const tagOf = (node: Node): string => (typeOf(node) === Node.ELEMENT_NODE ? nameOf(node as Element) : "");

const HTML = "http://www.w3.org/1999/xhtml";
/** Deeper than any real text; the parser itself stops at 512. */
const MOST_NESTED = 256;

const SILENT = new Set(["style", "link", "meta", "base", "title", "noscript", "col", "colgroup", "param", "source", "track", "wbr"]);
const SCRIPTS = new Set(["script", "template"]);
const EMBEDS = new Set(["iframe", "object", "embed", "applet", "frame", "frameset", "video", "audio", "canvas", "math", "portal", "fencedframe"]);
const FIELDS = new Set(["input", "select", "textarea", "button", "datalist", "option", "optgroup", "output", "meter", "progress"]);
const PICTURES = new Set(["img", "picture", "svg", "map", "area", "image"]);
const BLOCKS = new Set(["address", "article", "aside", "body", "caption", "center", "dd", "details", "dialog", "dir", "div", "dl", "dt", "fieldset", "figcaption", "figure", "footer", "form", "header", "hgroup", "html", "legend", "li", "main", "menu", "nav", "p", "search", "section", "summary"]);
const MARKS: Record<string, Mark> = { b: "strong", strong: "strong", i: "emphasis", em: "emphasis", code: "code", kbd: "code", samp: "code", tt: "code" };
const OTHER_MARKS = new Set(["u", "ins", "s", "strike", "del", "sup", "sub", "mark"]);

interface Style {
  marks: readonly Mark[];
  link: string | undefined;
  /** In `pre`: spaces and line ends stand as they are. */
  kept: boolean;
  /** Letters too small to be seen. */
  tiny: boolean;
  invisible: boolean;
}

type Block =
  | { kind: "text"; runs: DesignedRun[] }
  | { kind: "heading"; level: number; runs: DesignedRun[] }
  | { kind: "point"; ordered: boolean; list: number; runs: DesignedRun[] }
  | { kind: "quote"; runs: DesignedRun[] }
  | { kind: "code"; text: string }
  | { kind: "table"; header: boolean; rows: DesignedRun[][][] }
  | { kind: "line" };

/**
 * What a style attribute is called while its markup is read. WebKit gives even the elements of a
 * document that is never shown to the page's policy, which reports each style as refused.
 */
const STYLE = "data-pasted-style";
const TAG = /<[a-z](?:[^<>"']|"[^"]*"|'[^']*')*>/gi;
const withoutStyles = (html: string) => html.replace(TAG, (tag) => tag.replace(/(["'\s/])style(?=\s*=)/gi, `$1${STYLE}`));

/** The declarations of a `style` attribute, as text: it is never given to a style engine. */
function declared(element: Element): Map<string, string> {
  const out = new Map<string, string>();
  for (const one of attribute(element, STYLE).toLowerCase().split(";")) {
    const colon = one.indexOf(":");
    if (colon > 0) {
      out.set(one.slice(0, colon).trim(), one.slice(colon + 1).trim());
    }
  }
  return out;
}

/** One property of a style. */
const valueOf = (style: ReadonlyMap<string, string>, name: string) => style.get(name);

/** Hidden with all that is in it. */
function isHidden(element: Element, style: ReadonlyMap<string, string>): boolean {
  const small = (name: string) => /^[01](px)?$/.test(style.get(name) ?? "");
  const away = ["left", "right", "top", "bottom", "text-indent", "margin-left"].some((name) => /^-\d{3,}/.test(style.get(name) ?? ""));
  return (
    has(element, "hidden") ||
    /^none\b/.test(style.get("display") ?? "") ||
    Number.parseFloat(style.get("opacity") ?? "1") < 0.05 ||
    valueOf(style, "mso-hide") === "all" ||
    away ||
    // How pages keep words for screen readers alone, and others keep words from people.
    ((small("width") || small("height")) && /hidden|clip/.test(style.get("overflow") ?? ""))
  );
}

/** Whether words here are not seen, unless something inside says otherwise. */
function unseen(style: ReadonlyMap<string, string>, around: Style): Pick<Style, "tiny" | "invisible"> {
  const size = valueOf(style, "font-size");
  const visibility = style.get("visibility") ?? "";
  return {
    tiny: size === undefined ? around.tiny : /^(0*\.?\d*)(px|pt)?(\s|!|$)/.test(size) ? Number.parseFloat(size) <= 1 : Number.parseFloat(size) === 0,
    invisible: visibility === "" || visibility.startsWith("inherit") ? around.invisible : !visibility.startsWith("visible"),
  };
}

const LOOKS = ["color", "background", "background-color", "font-family", "font-size", "font", "text-align", "border"];

/** Spaces as a page shows them: one for several, none at the ends of a line. */
function tidy(runs: readonly DesignedRun[]): DesignedRun[] {
  const out: DesignedRun[] = [];
  let before = "\n";
  for (const run of runs) {
    let text = "";
    for (const char of run.text) {
      if (char === " " && (before === " " || before === "\n")) {
        continue;
      }
      if (char === "\n" && before === " ") {
        // The space is before the line end: here, or at the end of a run before.
        if (text !== "") {
          text = text.slice(0, -1);
        } else {
          const last = out.at(-1);
          if (last !== undefined) {
            last.text = last.text.slice(0, -1);
          }
        }
      }
      text += char;
      before = char;
    }
    out.push({ ...run, text });
  }
  for (let last = out.at(-1); last !== undefined; last = out.at(-1)) {
    last.text = last.text.trimEnd();
    if (last.text !== "") {
      break;
    }
    out.pop();
  }
  const [first] = out;
  if (first !== undefined) {
    first.text = first.text.trimStart();
  }
  return normalizeRuns(out as Run[]);
}

const joined = (texts: readonly (readonly DesignedRun[])[]): DesignedRun[] => tidy(texts.filter((runs) => runs.length > 0).flatMap((runs, index) => (index === 0 ? [...runs] : [{ text: "\n" }, ...runs])));

/** What a block says, in one text, where only a text can stand (a cell, a point of a list). */
function textsOf(block: Block): DesignedRun[][] {
  switch (block.kind) {
    case "code":
      return [[{ text: block.text }]];
    case "table":
      return block.rows.map((row) => row.flatMap((cell, index) => (index === 0 ? cell : [{ text: " " }, ...cell])));
    case "line":
      return [];
    default:
      return [block.runs];
  }
}

class Reader {
  readonly blocks: Block[] = [];
  private runs: DesignedRun[] = [];
  private lists = 0;
  private readonly rules: ReadingRules;

  constructor(rules: ReadingRules) {
    this.rules = rules;
  }

  /** What stands between two blocks is a paragraph. */
  flush(): void {
    const runs = tidy(this.runs);
    this.runs = [];
    if (runs.length > 0) {
      this.blocks.push({ kind: "text", runs });
    }
  }

  private inside(node: Node, style: Style, depth: number): void {
    for (const child of childrenOf(node)) {
      this.read(child, style, depth);
    }
  }

  /** What is in `node`, read apart from the text around it. */
  private apart(node: Node, style: Style, depth: number): Block[] {
    const reader = new Reader(this.rules);
    reader.inside(node, style, depth);
    reader.flush();
    return reader.blocks;
  }

  read(node: Node, style: Style, depth: number): void {
    const { report } = this.rules;
    if (typeOf(node) === Node.TEXT_NODE) {
      const text = cleanText(wordsOf(node), report, { tabs: style.kept });
      if ((style.tiny || style.invisible) && text.trim() !== "") {
        report.add("hidden");
      } else if (text !== "") {
        this.runs.push({ text: style.kept ? text : text.replace(/\s+/g, " "), marks: [...style.marks], ...(style.link === undefined ? {} : { link: style.link }) });
      }
      return;
    }
    if (typeOf(node) !== Node.ELEMENT_NODE) {
      return;
    }
    const element = node as Element;
    const name = nameOf(element);
    if (depth > MOST_NESTED) {
      report.add("deep");
      return;
    }
    if (SILENT.has(name)) {
      return;
    }
    if (SCRIPTS.has(name)) {
      report.add("scripts");
      return;
    }
    if (EMBEDS.has(name)) {
      report.add("embeds");
      return;
    }
    if (PICTURES.has(name)) {
      report.add("pictures");
      return;
    }
    if (FIELDS.has(name)) {
      report.add("fields");
      return;
    }
    if (spaceOf(element) !== HTML) {
      report.add("embeds");
      return;
    }
    if ([...attributesOf(element)].some((one) => one.name.startsWith("on"))) {
      report.add("scripts");
    }
    const look = declared(element);
    if (isHidden(element, look)) {
      if (wordsOf(element).trim() !== "") {
        report.add("hidden");
      }
      return;
    }
    // The bullet a word processor writes out before a point.
    if (valueOf(look, "mso-list") === "ignore") {
      return;
    }
    if (report.get("looks") === 0 && (name === "font" || LOOKS.some((property) => look.has(property)))) {
      report.add("looks");
    }
    const next = this.styled(element, name, look, style);
    switch (name) {
      case "br":
        this.runs.push({ text: "\n" });
        return;
      case "hr":
        this.flush();
        this.blocks.push({ kind: "line" });
        return;
      case "h1":
      case "h2":
      case "h3":
      case "h4":
      case "h5":
      case "h6": {
        this.flush();
        // A heading is strong already.
        const runs = joined(this.apart(element, next, depth + 1).flatMap(textsOf)).map((run) => ({ ...run, marks: run.marks?.filter((mark) => mark !== "strong") }));
        if (runs.length > 0) {
          this.blocks.push({ kind: "heading", level: Number(name[1]), runs: normalizeRuns(runs as Run[]) });
        }
        return;
      }
      case "ul":
      case "ol":
      case "menu":
      case "dir":
        this.flush();
        this.lists += 1;
        this.points(element, name === "ol", this.lists, next, depth, 0);
        return;
      case "blockquote":
        this.quote(element, next, depth);
        return;
      case "pre":
      case "listing":
      case "xmp": {
        this.flush();
        const text = plainText(this.kept(element, next, depth) as Run[]).replace(/^\n/, "").trimEnd();
        if (text !== "") {
          this.blocks.push({ kind: "code", text });
        }
        return;
      }
      case "table":
        this.table(element, next, depth);
        return;
      case "p": {
        const list = /^l(\d+)\b/.exec(valueOf(look, "mso-list") ?? "");
        if (list === null) {
          break;
        }
        this.flush();
        const runs = joined(this.apart(element, next, depth + 1).flatMap(textsOf));
        if (runs.length > 0) {
          this.blocks.push({ kind: "point", ordered: /^\W?[0-9a-z]{1,5}[.)]/i.test(markerOf(element)), list: -1 - Number(list[1]), runs });
        }
        if (/\blevel[2-9]\b/.test(valueOf(look, "mso-list") ?? "")) {
          report.add("levels");
        }
        return;
      }
      default:
    }
    if (BLOCKS.has(name)) {
      this.flush();
      this.inside(element, next, depth + 1);
      this.flush();
    } else {
      this.inside(element, next, depth + 1);
    }
  }

  /** The text of `pre`, with its spaces. */
  private kept(element: Element, style: Style, depth: number): DesignedRun[] {
    const reader = new Reader(this.rules);
    reader.inside(element, { ...style, kept: true }, depth + 1);
    return [...reader.blocks.flatMap((block) => textsOf(block).flatMap((runs) => [...runs, { text: "\n" }])), ...reader.runs];
  }

  private styled(element: Element, name: string, look: ReadonlyMap<string, string>, style: Style): Style {
    const { report, text: rules } = this.rules;
    const marks = new Set(style.marks);
    const mark = Object.hasOwn(MARKS, name) ? MARKS[name] : undefined;
    if (mark !== undefined) {
      marks.add(mark);
    }
    // Some editors wrap everything in a `b` that says it is not bold, and make bold with a span.
    const weight = valueOf(look, "font-weight") ?? "";
    if (/^(normal|lighter|[1-4]00)\b/.test(weight)) {
      marks.delete("strong");
    } else if (/^(bold|bolder|[6-9]00)\b/.test(weight)) {
      marks.add("strong");
    }
    const slant = valueOf(look, "font-style") ?? "";
    if (slant.startsWith("normal")) {
      marks.delete("emphasis");
    } else if (/^(italic|oblique)/.test(slant)) {
      marks.add("emphasis");
    }
    const lines = `${valueOf(look, "text-decoration") ?? ""} ${valueOf(look, "text-decoration-line") ?? ""}`;
    if ((OTHER_MARKS.has(name) || (name !== "a" && /underline|line-through/.test(lines)) || /^(super|sub)\b/.test(valueOf(look, "vertical-align") ?? "")) && wordsOf(element).trim() !== "") {
      report.add("marks");
    }
    for (const one of marks) {
      if (!rules.marks[one]) {
        marks.delete(one);
        if (!style.marks.includes(one)) {
          report.add("marks");
        }
      }
    }
    const href = name === "a" && has(element, "href") ? attribute(element, "href") : null;
    return { ...style, ...unseen(look, style), marks: [...marks], link: href === null ? style.link : this.link(href, element) };
  }

  /** Where a link leads, if the text may have it; its words stay in any case. */
  private link(href: string, element: Element): string | undefined {
    const { report, text: rules, origin } = this.rules;
    const address = href.trim();
    const own = address === origin || address.startsWith(`${origin}/`) ? address.slice(origin.length) || "/" : address;
    // A path in someone else's page leads to their site, not to this one.
    if ((own === address && own.startsWith("/")) || !mayLink(own, rules.links)) {
      if (wordsOf(element).trim() !== "") {
        report.add("links");
      }
      return undefined;
    }
    return own;
  }

  /** The points of a list; those of lists inside it follow the point they are under. */
  private points(element: Element, ordered: boolean, list: number, style: Style, depth: number, level: number): void {
    const { report } = this.rules;
    if (level === 1) {
      report.add("levels");
    }
    if (depth > MOST_NESTED) {
      report.add("deep");
      return;
    }
    for (const child of childrenOf(element)) {
      const name = tagOf(child);
      if (name === "ul" || name === "ol") {
        this.points(child as Element, ordered, list, style, depth + 1, level + 1);
        continue;
      }
      const before = this.blocks.length;
      this.read(child, style, depth + 1);
      this.flush();
      // All that one point says is one text, until a list inside it begins.
      const said = this.blocks.splice(before);
      let texts: DesignedRun[][] = [];
      const point = () => {
        const runs = joined(texts);
        texts = [];
        if (runs.length > 0) {
          this.blocks.push({ kind: "point", ordered, list, runs });
        }
      };
      for (const block of said) {
        if (block.kind === "point") {
          point();
          this.blocks.push({ ...block, ordered, list });
          if (level === 0 && report.get("levels") === 0) {
            report.add("levels");
          }
        } else {
          texts.push(...textsOf(block));
        }
      }
      point();
    }
  }

  private quote(element: Element, style: Style, depth: number): void {
    this.flush();
    const said = this.apart(element, style, depth + 1);
    if (said.every((block) => block.kind === "text")) {
      const runs = joined(said.flatMap(textsOf));
      if (runs.length > 0) {
        this.blocks.push({ kind: "quote", runs });
      }
    } else {
      // A quote is one text here: with a list or a table in it, those are worth more.
      this.blocks.push(...said);
    }
  }

  private table(element: Element, style: Style, depth: number): void {
    this.flush();
    const rows: DesignedRun[][][] = [];
    /** Cells that reach down from a row above: column → rows still to fill. */
    const reaching = new Map<number, number>();
    let headed = false;
    const span = (cell: Element, name: string) => Math.min(Math.max(1, Math.trunc(Number(attribute(cell, name))) || 1), 1000);
    const row = (line: Element, inHead: boolean) => {
      const cells: DesignedRun[][] = [];
      let heads = 0;
      let own = 0;
      const skip = () => {
        for (let left = reaching.get(cells.length) ?? 0; left > 0; left = reaching.get(cells.length) ?? 0) {
          reaching.set(cells.length, left - 1);
          cells.push([]);
        }
      };
      for (const cell of childrenOf(line)) {
        const name = tagOf(cell);
        if (name !== "td" && name !== "th") {
          continue;
        }
        const one = cell as Element;
        skip();
        const look = declared(one);
        const hidden = isHidden(one, look);
        if (hidden && wordsOf(one).trim() !== "") {
          this.rules.report.add("hidden");
        }
        const said = hidden ? [] : joined(this.apart(one, name === "th" ? style : this.styled(one, name, look, style), depth + 2).flatMap(textsOf));
        own += 1;
        heads += name === "th" ? 1 : 0;
        const down = span(one, "rowspan") - 1;
        const wide = Math.min(span(one, "colspan"), Math.max(1, 4 * TABLE_COLUMNS - cells.length));
        for (let index = 0; index < wide; index += 1) {
          if (down > 0) {
            reaching.set(cells.length, down);
          }
          cells.push(index === 0 ? said : []);
        }
      }
      skip();
      if (rows.length === 0 && own > 0) {
        headed = inHead || heads === own;
      }
      if (own > 0) {
        rows.push(cells);
      }
    };
    const lines = (holder: Element, inHead: boolean) => {
      for (const child of childrenOf(holder)) {
        const name = tagOf(child);
        if (name === "tr") {
          row(child as Element, inHead);
        } else if (name === "thead" || name === "tbody" || name === "tfoot") {
          lines(child as Element, name === "thead");
        } else if (name !== "") {
          // A caption, or what has no place in a table.
          this.read(child, style, depth + 1);
          this.flush();
        }
      }
    };
    lines(element, false);
    const [only] = rows;
    if (rows.length === 1 && only?.length === 1) {
      // One cell is no table: a page laid out with one, or a single cell of a sheet.
      this.blocks.push({ kind: "text", runs: only[0] ?? [] });
    } else if (rows.length > 0) {
      this.blocks.push({ kind: "table", header: headed, rows });
    }
  }

  /** The parts for all that was read. */
  parts(): DesignedPart[] {
    const { newId, report } = this.rules;
    const out: DesignedPart[] = [];
    // The page has its title already: with a main heading in the text, all go down by one level.
    const down = this.blocks.some((block) => block.kind === "heading" && block.level === 1) ? 1 : 0;
    let list = null as { of: number; items: DesignedRun[][] } | null;
    for (const block of this.blocks) {
      if (block.kind === "point") {
        for (const runs of withinLimits(block.runs)) {
          if (list?.of !== block.list || list.items.length === LIST_ITEMS) {
            list = { of: block.list, items: [] };
            out.push({ kind: "list", id: newId(), ordered: block.ordered, items: list.items });
          }
          list.items.push(runs);
        }
        continue;
      }
      list = null;
      switch (block.kind) {
        case "text":
          out.push(...paragraphs(block.runs, newId));
          break;
        case "heading": {
          const [text = [], ...more] = withinLimits(block.runs);
          out.push({ kind: "heading", id: newId(), level: Math.min(6, block.level + down), text }, ...more.flatMap((runs) => paragraphs(runs, newId)));
          break;
        }
        case "quote":
          out.push(...withinLimits(block.runs).map((text): DesignedPart => ({ kind: "quote", id: newId(), text })));
          break;
        case "code": {
          for (let rest = block.text; rest !== ""; ) {
            const text = cutBytes(rest, CODE_BYTES);
            out.push({ kind: "code", id: newId(), text });
            rest = rest.slice(text.length);
          }
          break;
        }
        case "table":
          out.push(...tables(block.rows, block.header, newId, report));
          break;
        case "line":
          out.push({ kind: "separator", id: newId() });
      }
    }
    return out;
  }
}

/** The bullet or number a word processor wrote before a point. */
function markerOf(element: Element): string {
  for (const child of childrenOf(element)) {
    if (typeOf(child) === Node.ELEMENT_NODE) {
      if (valueOf(declared(child as Element), "mso-list") === "ignore") {
        return wordsOf(child).trim();
      }
      const inside = markerOf(child as Element);
      if (inside !== "") {
        return inside;
      }
    }
  }
  return "";
}

/** What `html` says, as parts. */
export function readMarkup(html: string, rules: ReadingRules): DesignedPart[] {
  const doc = new DOMParser().parseFromString(withoutStyles(html), "text/html");
  const reader = new Reader(rules);
  reader.read(doc.documentElement, { marks: [], link: undefined, kept: false, tiny: false, invisible: false }, 0);
  reader.flush();
  return reader.parts();
}

/** Whether `parts` have anything a plain reading loses. */
export function isFormatted(parts: readonly DesignedPart[]): boolean {
  const marked = (runs: readonly DesignedRun[]) => runs.some((run) => run.link !== undefined || (run.marks ?? []).length > 0);
  return parts.some((part) => (part.kind === "paragraph" ? marked(part.text) : part.kind === "table" ? part.rows.some((row) => row.some(marked)) : true));
}

/** The same words without their formatting: paragraphs, and tables, which are no formatting. */
export function plainParts(parts: readonly DesignedPart[], newId: () => string): DesignedPart[] {
  const plain = (runs: readonly DesignedRun[]): DesignedRun[] => {
    const text = plainText(runs as readonly Run[]);
    return text === "" ? [] : [{ text }];
  };
  return parts.flatMap((part): DesignedPart[] => {
    switch (part.kind) {
      case "paragraph":
      case "heading":
      case "quote":
        return paragraphs(plain(part.text), newId);
      case "list":
        return part.items.flatMap((item) => paragraphs(plain(item), newId));
      case "code":
        return part.text.split(/\n{2,}/).flatMap((text) => paragraphs(plain([{ text }]), newId));
      case "table":
        return [{ ...part, rows: part.rows.map((row) => row.map(plain)) }];
      default:
        return [];
    }
  });
}
