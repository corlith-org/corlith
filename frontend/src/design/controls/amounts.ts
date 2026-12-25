/** Numbers as people say them (24 px, 1.5 s, 80 %) and as designs store them: whole thousandths. */
import type { Length, PlainLength } from "../../types/design";
import { TABLE } from "../compile/compile";
import type { LengthType, NumberType, TypeRef, Within } from "./types";
import { typeOf } from "./types";

/** How a number is shown and how far its slider goes. `least` and `most` are the table's; both are in shown units. */
export interface Amount {
  /** Stored for each one that is shown. */
  factor: number;
  sign: string;
  step: number;
  least: number;
  most: number;
  /** The slider's ends: what is usual. The number field takes all the table allows. */
  from: number;
  to: number;
}

const tidy = (value: number) => Math.round(value * 1000) / 1000;
export const shown = (stored: number, { factor }: Pick<Amount, "factor">) => tidy(stored / factor);
export function stored(value: number, { factor, least, most }: Pick<Amount, "factor" | "least" | "most">): number {
  return Math.round(Math.min(most, Math.max(least, value)) * factor);
}

/** Usual ranges in pixels, by property or by the name of a value inside one. */
const PIXELS: Record<string, [number, number]> = {
  width: [0, 1200],
  min_width: [0, 1200],
  max_width: [0, 1200],
  basis: [0, 1200],
  height: [0, 800],
  min_height: [0, 800],
  max_height: [0, 800],
  fit: [80, 600],
  font_size: [8, 96],
  letter_spacing: [-5, 20],
  word_spacing: [-5, 40],
  margin: [-80, 160],
  inset: [-200, 200],
  radius: [0, 64],
  border_width: [0, 20],
  text_outline: [0, 10],
  depth: [100, 2000],
  blur: [0, 60],
  x: [-60, 60],
  y: [-60, 60],
  spread: [-30, 30],
};
const NUMBERS: Record<string, [number, number]> = {
  line_height: [0.8, 3],
  brightness: [0, 200],
  contrast: [0, 200],
  saturation: [0, 200],
  scale: [0, 200],
  skew: [-45, 45],
  order: [-10, 10],
  text_columns: [1, 6],
  speed: [0, 2],
};

const usual = (table: Record<string, [number, number]>, { key, property }: Within) => (Object.hasOwn(table, key) ? table[key] : Object.hasOwn(table, property) ? table[property] : undefined);

function amount(factor: number, sign: string, step: number, type: { min: number; max: number }, range: [number, number] | undefined): Amount {
  const [least, most] = [type.min / factor, type.max / factor];
  const [from, to] = range ?? [least, most];
  return { factor, sign, step, least, most, from: Math.max(least, from), to: Math.min(most, to) };
}

/** A number or whole number of the table. Shares are per cent; times are seconds. */
export function amountOf(type: NumberType, within: Within): Amount {
  const range = usual(NUMBERS, within);
  if (type.unit === "ms") {
    return amount(1000, "s", 0.05, type, range);
  }
  if (type.type === "whole") {
    return amount(1, "", 1, type, range);
  }
  if (type.unit === "%") {
    return amount(1000, "%", 1, type, range);
  }
  if (type.unit === "deg") {
    return amount(1000, "°", 1, type, range ?? (type.min < 0 ? [-180, 180] : undefined));
  }
  // A line's height is told in lines; everything else without a unit is a share of the usual.
  return within.key === "line_height" ? amount(1000, "×", 0.05, type, range) : amount(10, "%", 1, type, range);
}

const PER_LETTER = 16;
/** A length in `unit`. */
export function lengthAmount(type: LengthType, unit: string, within: Within): Amount {
  const pixels = usual(PIXELS, within) ?? [Math.max(-160, type.min / 1000), 160];
  const range: [number, number] = unit === "px" ? pixels : unit === "rem" || unit === "em" ? [pixels[0] / PER_LETTER, pixels[1] / PER_LETTER] : [type.min < 0 ? -100 : 0, 100];
  return amount(1000, unit, unit === "rem" || unit === "em" ? 0.05 : 1, type, range);
}

/** The unit a length begins with. */
export function firstUnit(type: LengthType, { key, property }: Within): string {
  const wanted = (key === "width" && property === "width") || key === "basis" ? "%" : key === "line_height" ? "em" : "px";
  return type.units.includes(wanted) ? wanted : (type.units[0] ?? "px");
}

/** `value` in another unit: the same size where that can be known, otherwise the same number. */
export function converted(value: { length: number; unit: string }, unit: string, type: LengthType, within: Within): PlainLength {
  const letters = (one: string) => one === "rem" || one === "em";
  let length = value.length;
  if (value.unit === "px" && letters(unit)) {
    length /= PER_LETTER;
  } else if (letters(value.unit) && unit === "px") {
    length *= PER_LETTER;
  } else if (!(letters(value.unit) && letters(unit))) {
    const { from, to } = lengthAmount(type, unit, within);
    length = Math.min(to * 1000, Math.max(from * 1000, length));
  }
  return { length: Math.min(type.max, Math.max(type.min, Math.round(length))), unit: unit as "px" };
}

// What a value is when it is first added ------------------------------------------------------

const px = (value: number): Length => ({ length: value * 1000, unit: "px" });
const STARTS: Record<string, unknown> = {
  "drawn.x": px(0),
  "drawn.y": px(4),
  "drawn.blur": px(12),
  "drawn.colour": { token: "text", opacity: 250 },
  "text_shadow.x": px(0),
  "text_shadow.y": px(2),
  "text_shadow.blur": px(4),
  "text_shadow.colour": { token: "text", opacity: 300 },
  "text_outline.width": px(1),
  "border_width.border_width": px(1),
  "move.y": px(-4),
  "speed.time": 200,
  "speed.easing": "soft",
  "font_weight.font_weight": 400,
  "line_height.line_height": 1500,
  "font_size.font_size": px(16),
  equal: 2,
  shares: [1, 2],
  fit: px(240),
  depth: px(800),
  turn: 5000,
  turn_x: 20_000,
  turn_y: 20_000,
  blur: px(4),
  brightness: 1100,
  contrast: 1100,
  saturation: 1200,
  hue: 30_000,
  "proportion.width": 16,
  "proportion.height": 9,
};

const startOf = (within: Within): unknown => STARTS[`${within.property}.${within.key}`] ?? STARTS[within.key];

/** A value the table takes, to begin with; `null` where only the person can choose (a file). */
export function initial(ref: TypeRef, within: Within): unknown {
  const known = startOf(within);
  const type = typeOf(ref);
  // One name may stand for a list and for what is in it: the start of each has its own shape.
  if (known !== undefined && Array.isArray(known) === (type.type === "layers")) {
    return type.type === "list" ? [known] : known;
  }
  switch (type.type) {
    case "choice":
      return Object.keys(type.choices)[0] ?? null;
    case "colour":
      return { token: "accent" };
    case "font":
      return { token: "body" };
    case "file":
      return null;
    case "name": {
      const names = Object.keys(TABLE.scales[type.scale] ?? {});
      return names.includes("m") ? "m" : (names[0] ?? "m");
    }
    case "length":
      return { length: Math.max(type.min, 0), unit: firstUnit(type, within) };
    case "number":
      // Shares of the usual (a scale, an opacity) begin at the usual.
      return type.unit === undefined ? Math.min(type.max, 1000) : Math.max(type.min, 0);
    case "whole":
      return Math.max(type.min, 1);
    case "list":
      return [initial(type.of, within)];
    case "layers":
      if (ref === "stops") {
        return [{ colour: { token: "accent" }, at: 0 }, { colour: { token: "surface" }, at: 100_000 }];
      }
    {
      const begun = Array.from({ length: type.min ?? 1 }, () => initial(type.of, within));
      return begun.includes(null) ? null : begun;
    }
    case "record": {
      const fields = Object.entries(type.fields).filter(([, field]) => field.default === undefined);
      const values = fields.map(([key, field]): [string, unknown] => [key, key === "angle" ? 90_000 : initial(field.value, { property: within.key, key })]);
      return values.some(([, value]) => value === null) ? null : Object.fromEntries(values);
    }
    case "one_of": {
      const [first] = Object.entries(type.variants);
      return first === undefined ? null : initialForm(first[0], first[1]);
    }
  }
}

/** One form of a value that has several: `{ linear: … }`. */
export function initialForm(form: string, ref: TypeRef): Record<string, unknown> | null {
  const value = initial(ref, { property: form, key: form });
  return value === null ? null : { [form]: value };
}
