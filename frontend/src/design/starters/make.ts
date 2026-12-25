/**
 * What the ready-made sections and pages are written with. A starter is made of ordinary parts in
 * the theme's own colours, fonts and sizes, so it looks at home on any site; widths go by the room
 * there is (`fluid`, `fit`), so it needs none of the site's devices. Its words say what belongs
 * there, in the language of the page: `examples.ts` finds those that were left.
 */
import type { Translate } from "../../hooks/useMessages";
import type { BoxElement, Colour, ColourToken, DesignedPart, DesignedRun, HeadingLevel, Length, LinkChoice, Look, OwnDesign, PageDesign, PartDesign } from "../../types/design";

/** The drawings that come with the starters, by the name of their file. */
export type PictureName = "hills" | "table" | "street" | "leaves" | "lights" | "stones" | "person-one" | "person-two" | "person-three";
/** The files they are on this site. One that is missing is left out of what is made. */
export type Pictures = Readonly<Partial<Record<PictureName, string>>>;

type Level = HeadingLevel;

export const rem = (amount: number): Length => ({ length: Math.round(amount * 1000), unit: "rem" });
/** From `least` in a narrow window to `most` (both in rem) in one of 1,280 pixels. */
export const fluid = (least: number, most: number): Length => ({ between: [{ length: Math.round(least * 1000), unit: "rem" }, { length: Math.round(most * 1250), unit: "vw" }, { length: Math.round(most * 1000), unit: "rem" }] });
export const token = (name: ColourToken, opacity?: number): Colour => ({ token: name, ...(opacity === undefined ? {} : { opacity }) });
export const plain = (name: ColourToken): Look => ({ background: [{ colour: token(name) }] });
/** Columns that go under one another where each would be narrower than `least` rem. */
export const columns = (least: number, gap = 2): Look => ({ layout: "grid", grid_columns: { fit: rem(least) }, gap: [fluid(gap * 0.75, gap)] });
export const column = (gap: number, more: Look = {}): Look => ({ layout: "column", gap: [rem(gap)], ...more });

/** How a part looks: the part itself, and its other areas by name. */
export interface Dress extends Omit<PartDesign, "styles"> {
  base?: Look;
  hover?: Look;
  areas?: Record<string, Look>;
}

/** Stands where a number belongs: nobody takes it for a fact. */
export const NO_NUMBER = "00";

/** What an example is, for the list before publishing. A `claim` would be read as true: a quote, a promise. */
export type ExampleKind = "words" | "claim" | "number";

export class Maker {
  readonly looks: Record<string, PartDesign> = {};
  private readonly newId: () => string;
  private readonly pictures: Pictures;
  private readonly translate: Translate;
  /** Every text it wrote that waits for the owner's own. */
  readonly examples = new Map<string, ExampleKind>();
  /** The words of its buttons, which lead nowhere until the owner says where. */
  readonly buttonWords = new Set<string>();
  /** The level of the first title: the page's main one where the page has no other. */
  readonly first: Level;

  constructor(newId: () => string, pictures: Pictures, translate: Translate, first: Level = 2) {
    this.newId = newId;
    this.translate = translate;
    this.pictures = pictures;
    this.first = first;
  }

  id(): string {
    return this.newId();
  }

  private example(id: string, kind: ExampleKind): string {
    const words = this.translate(id);
    this.examples.set(words, kind);
    return words;
  }

  /** Words that say what to write in their place. */
  readonly t = (id: string): string => this.example(id, "words");
  /** Words that would be taken for a promise, or for what somebody said. */
  readonly claim = (id: string): string => this.example(id, "claim");
  /** Words that can stay as they are. */
  readonly ready = (id: string): string => this.translate(id);

  /** `NO_NUMBER`, or `shape` made of it: a time, a date. */
  number(shape = NO_NUMBER): string {
    this.examples.set(shape, "number");
    return shape;
  }

  file(name: PictureName): string | undefined {
    return this.pictures[name];
  }

  /** `part`, with its look noted. */
  dressed<Made extends DesignedPart>(part: Made, { base, hover, areas, ...more }: Dress = {}): Made {
    const styles = {
      ...(base === undefined && hover === undefined ? {} : { self: { ...(base === undefined ? {} : { base }), ...(hover === undefined ? {} : { hover }) } }),
      ...Object.fromEntries(Object.entries(areas ?? {}).map(([area, look]) => [area, { base: look }])),
    };
    const entry: PartDesign = { ...more, ...(Object.keys(styles).length === 0 ? {} : { styles }) };
    if (Object.keys(entry).length > 0) {
      this.looks[part.id] = entry;
    }
    return part;
  }

  box(parts: readonly (DesignedPart | null)[], dress?: Dress): DesignedPart {
    return this.dressed({ kind: "box", id: this.id(), parts: parts.filter((part) => part !== null) }, dress);
  }

  heading(text: string, level: Level, base?: Look): DesignedPart {
    return this.dressed({ kind: "heading", id: this.id(), level, text: [{ text }] }, { base: { type: level < 3 ? "title" : "subtitle", text_wrap: "balanced", ...base } });
  }

  text(text: string | DesignedRun[], base?: Look): DesignedPart {
    const part: DesignedPart = { kind: "paragraph", id: this.id(), text: typeof text === "string" ? [{ text }] : text };
    return this.dressed(part, base === undefined ? undefined : { base });
  }

  /** The words that lead in: larger and quieter. */
  lead(text: string, base?: Look): DesignedPart {
    return this.text(text, { font_size: fluid(1.125, 1.25), text_colour: token("muted"), text_wrap: "pretty", ...base });
  }

  /** A few words over a title that say what follows. */
  over(text: string, base?: Look): DesignedPart {
    return this.text(text, { type: "small", font_weight: 600, letter_spacing: { length: 40, unit: "em" }, text_colour: token("link"), ...base });
  }

  /** `quiet`: with an outline alone, for what matters less. One without a link is listed with the examples (`examples.ts`). */
  button(text: string, { link, quiet = false, base }: { link?: LinkChoice; quiet?: boolean; base?: Look } = {}): DesignedPart {
    this.buttonWords.add(text);
    const shape: Look = { padding: [rem(0.75), rem(1.5)], radius: [{ size: "m" }], font_weight: 600, border_style: "solid", border_width: [{ length: 2000, unit: "px" }] };
    const look: Look = quiet
      ? { ...shape, background: [{ colour: token("background", 0) }], text_colour: token("text"), border_colour: token("text", 400) }
      : { ...shape, ...plain("accent"), text_colour: token("accent_text"), border_colour: token("accent") };
    return this.dressed({ kind: "button", id: this.id(), text, ...(link === undefined ? {} : { link }) }, { base: { ...look, ...base }, hover: quiet ? { border_colour: token("text") } : { shadow: [{ size: "m" }] } });
  }

  buttons(buttons: readonly DesignedPart[], centred = false): DesignedPart {
    return this.box(buttons, { base: { layout: "row", wrap: "yes", gap: [rem(0.75)], ...(centred ? { spread: "centre" } : {}) } });
  }

  picture(name: PictureName, alt: string, picture: Look = {}, base?: Look): DesignedPart | null {
    const file = this.file(name);
    return file === undefined ? null : this.dressed({ kind: "image", id: this.id(), file, alt }, { ...(base === undefined ? {} : { base }), areas: { picture: { width: { length: 100_000, unit: "%" }, picture_fit: "cover", radius: [{ size: "l" }], ...picture } } });
  }

  icon(name: string, base: Look = {}): DesignedPart {
    return this.dressed({ kind: "icon", id: this.id(), icon: { name } }, { base: { width: rem(3), height: rem(3), padding: [rem(0.75)], font_size: rem(1.5), radius: [{ size: "m" }], text_colour: token("accent_text"), ...plain("accent"), ...base } });
  }

  /** A band across the page with `parts` in the middle of it, `wide` rem at most. */
  section(parts: readonly (DesignedPart | null)[], { tone = "background", wide = 72, inner = column(2.5), base, element = "section", anchor }: { tone?: ColourToken | null; wide?: number; inner?: Look; base?: Look; element?: BoxElement; anchor?: string } = {}): DesignedPart {
    const within = this.box(parts, { base: { width: { length: 100_000, unit: "%" }, max_width: rem(wide), margin: [{ length: 0, unit: "px" }, { auto: true }], ...inner } });
    return this.box([within], { element, ...(anchor === undefined ? {} : { anchor }), base: { padding: [fluid(3, 6), fluid(1.25, 3)], ...(tone === null ? {} : plain(tone)), ...base } });
  }

  /** What a section begins with. */
  opening(title: string, words: string | null, { over, centred = false }: { over?: string; centred?: boolean } = {}): DesignedPart {
    const middle: Look = centred ? { text_align: "centre", margin: [{ length: 0, unit: "px" }, { auto: true }] } : {};
    return this.box([over === undefined ? null : this.over(over), this.heading(title, 2), words === null ? null : this.lead(words)], { base: column(0.75, { max_width: rem(44), ...middle }) });
  }

  card(parts: readonly (DesignedPart | null)[], base: Look = {}): DesignedPart {
    return this.box(parts, { base: column(0.75, { padding: [fluid(1.25, 2)], radius: [{ size: "l" }], ...plain("surface"), ...base }) });
  }
}

/** `sections` one after another: where two have the same ground no line parts them, so the room between is one section's, not two's. */
export function joined(maker: Maker, sections: DesignedPart[]): DesignedPart[] {
  const base = (part: DesignedPart | undefined): Look | undefined => (part === undefined ? undefined : maker.looks[part.id]?.styles?.self?.base);
  sections.forEach((part, at) => {
    const own = base(part);
    const before = base(sections[at - 1]);
    const [top, side] = own?.padding ?? [];
    const under = own?.background;
    if (own !== undefined && top !== undefined && side !== undefined && under !== undefined && under.length === 1 && JSON.stringify(under) === JSON.stringify(before?.background)) {
      maker.dressed(part, { ...maker.looks[part.id], base: { ...own, padding: [{ length: 0, unit: "px" }, side, top, side] } });
    }
  });
  return sections;
}

export type MakeSection = (maker: Maker) => DesignedPart;

/** One of the starters. `title` and `group` are messages. */
export interface Starter {
  /** Its name in tests and lists. */
  name: string;
  title: string;
  group: string;
  /** The drawings it shows. */
  pictures: readonly PictureName[];
  make: (maker: Maker) => DesignedPart[];
  /** For a whole page: its own settings. */
  page?: PageDesign;
}

export interface MadeStarter {
  parts: DesignedPart[];
  design: OwnDesign;
  examples: ReadonlyMap<string, ExampleKind>;
  buttonWords: ReadonlySet<string>;
}

/** What `starter` puts on a page, its words by `translate`. `main`: its first title is the page's main one. */
export function made(starter: Starter, newId: () => string, pictures: Pictures, translate: Translate, main = starter.page?.hide_title === true): MadeStarter {
  const maker = new Maker(newId, pictures, translate, main ? 1 : 2);
  const parts = starter.make(maker);
  return { parts, design: { version: 1, ...(starter.page === undefined ? {} : { page: starter.page }), parts: maker.looks }, examples: maker.examples, buttonWords: maker.buttonWords };
}
