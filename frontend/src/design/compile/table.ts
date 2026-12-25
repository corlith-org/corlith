/**
 * The table of properties (`crates/corlith-design/properties.json`, the one place a property is
 * defined) and a typed value of it as CSS: the same as `crates/corlith-design/src/table.rs`,
 * byte for byte. Change both together; `samples/` holds them to each other.
 */

/** A value the table does not allow, and where it was found. */
export class Refusal extends Error {
  readonly at: string;
  readonly reason: string;

  constructor(at: string, reason: string) {
    super(`${at}: ${reason}`);
    this.at = at;
    this.reason = reason;
  }
}

/** One screen size beside the wide one: a limit downwards (`max`) or upwards (`min`), in pixels. */
export interface Device {
  name: string;
  max?: number;
  min?: number;
}

type TypeRef = string | ValueType;

interface Field {
  value: TypeRef;
  default?: string;
}

type ValueType =
  | { type: "choice"; choices: Record<string, string> }
  | { type: "colour" }
  | { type: "font" }
  | { type: "file" }
  | { type: "name"; scale: string }
  | { type: "length"; units: string[]; min: number; max: number; scale?: string; auto?: boolean; css?: string }
  | { type: "number" | "whole"; min: number; max: number; unit?: string; css?: string }
  | { type: "list"; of: TypeRef; css: Record<string, string> }
  | { type: "layers"; of: TypeRef; min?: number; max: number; join: string; last_only?: string[] }
  | { type: "record"; css: string; fields: Record<string, Field> }
  | { type: "one_of"; variants: Record<string, TypeRef> };

export interface Property {
  name: string;
  group: string;
  for: string[];
  states?: boolean;
  focus?: boolean;
  permission?: string | Record<string, string>;
  css?: string;
  value: TypeRef;
}

export interface Table {
  version: number;
  colours: Record<string, string>;
  fonts: Record<string, string>;
  scales: Record<string, Record<string, string>>;
  devices: Device[];
  limits: Record<string, number>;
  /** Rules of the core's own parts for each of the site's devices, whose name is written for `@`: in the site's sheet. */
  screens: string[];
  /** The names of the core's own drawings, by what they are for. */
  drawings: Record<string, string[]>;
  /** The areas that are no element of their own, and what of the element they are written as. */
  pseudo: Record<string, string>;
  kinds: Record<string, Record<string, string[]>>;
  types: Record<string, ValueType>;
  properties: Property[];
}

export type JsonObject = Record<string, unknown>;

export function isObject(value: unknown): value is JsonObject {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** The entry `key` of `map` itself, never one every object inherits (`constructor`). */
export function own<T>(map: Record<string, T>, key: string): T | undefined {
  return Object.hasOwn(map, key) ? map[key] : undefined;
}

/**
 * An object to be filled under keys a document chose. `{}` would lose the key `__proto__` and
 * already seem to hold `constructor`; this one inherits nothing.
 */
export function keyed<T>(): Record<string, T> {
  return Object.create(null) as Record<string, T>;
}

/** A name a person gave a colour, a size, a type style: the only text of a design that reaches CSS. */
export function isName(value: unknown): value is string {
  return typeof value === "string" && /^[a-z][a-z0-9_]{0,31}$/.test(value);
}

export function dashed(name: string): string {
  return name.replaceAll("_", "-");
}

function refuse(reason: string): never {
  throw new Refusal("", reason);
}

/** Whole thousandths as the shortest decimal: `1500` is `1.5`, `-250` is `-0.25`. */
export function thousandths(value: number): string {
  const size = Math.abs(value);
  const rest = String(size % 1000)
    .padStart(3, "0")
    .replace(/0+$/, "");
  return `${value < 0 ? "-" : ""}${Math.floor(size / 1000)}${rest === "" ? "" : `.${rest}`}`;
}

function whole(value: unknown, min: number, max: number): number {
  if (typeof value !== "number" || !Number.isInteger(value) || value < min || value > max) {
    refuse("not a whole number within the limits");
  }
  return value;
}

/** `text` with `{key}` replaced; the value is never read as a pattern. */
function fill(text: string, key: string, value: string): string {
  return text.split(`{${key}}`).join(value);
}

function within(css: string | undefined, value: string): string {
  return css === undefined ? value : fill(css, "", value);
}

/** The value at `key` of an object holding exactly that key (and `also`). */
function only(object: JsonObject, key: string, also: readonly string[] = []): unknown {
  return Object.keys(object).every((name) => name === key || also.includes(name)) ? own(object, key) : undefined;
}

function colourCss(table: Table, value: unknown): string {
  if (!isObject(value)) {
    refuse("not a colour");
  }
  const hex = only(value, "hex");
  if (typeof hex === "string") {
    return /^#(?:[0-9a-f]{6}|[0-9a-f]{8})$/.test(hex) ? hex : refuse("not a colour code");
  }
  const token = only(value, "token", ["opacity"]);
  const site = only(value, "site", ["opacity"]);
  let colour: string;
  if (typeof token === "string") {
    colour = own(table.colours, token) ?? refuse("no such colour");
  } else {
    colour = isName(site) ? `var(--corlith-colour-${dashed(site)})` : refuse("not a colour");
  }
  return Object.hasOwn(value, "opacity")
    ? `color-mix(in srgb,${colour} ${thousandths(whole(value.opacity, 0, 1000) * 100)}%,transparent)`
    : colour;
}

function fontCss(table: Table, value: unknown): string {
  if (!isObject(value)) {
    refuse("not a font");
  }
  const token = only(value, "token");
  if (typeof token === "string") {
    return own(table.fonts, token) ?? refuse("no such font");
  }
  const site = only(value, "site");
  return isName(site) ? `var(--corlith-family-${dashed(site)})` : refuse("not a font");
}

/** `{ size }` or `{ length, unit }`. */
function lengthCss(of: Extract<ValueType, { type: "length" }>, value: unknown): string {
  if (!isObject(value)) {
    refuse("not a length");
  }
  const size = only(value, "size");
  if (of.scale !== undefined && typeof size === "string") {
    return isName(size) ? `var(--corlith-${of.scale}-${dashed(size)})` : refuse("not a name");
  }
  const number = only(value, "length", ["unit"]);
  const unit = own(value, "unit");
  if (typeof unit !== "string" || !of.units.includes(unit)) {
    refuse("not a unit this takes");
  }
  return `${thousandths(whole(number, of.min, of.max))}${unit}`;
}

function css(table: Table, ref: TypeRef, value: unknown): string {
  const of = typeof ref === "string" ? (own(table.types, ref) ?? refuse("the table lacks this type")) : ref;
  switch (of.type) {
    case "choice":
      return (typeof value === "string" ? own(of.choices, value) : undefined) ?? refuse("not one of the choices");
    case "colour":
      return colourCss(table, value);
    case "font":
      return fontCss(table, value);
    case "file":
      return typeof value === "string" && /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(value) ? "" : refuse("not a file");
    case "name":
      return isName(value) ? `var(--corlith-${of.scale}-${dashed(value)})` : refuse("not a name");
    case "length": {
      if (!isObject(value)) {
        refuse("not a length");
      }
      const between = only(value, "between");
      if (of.auto === true && only(value, "auto") === true) {
        return within(of.css, "auto");
      }
      if (Array.isArray(between)) {
        return between.length === 3
          ? within(of.css, `clamp(${between.map((item) => lengthCss(of, item)).join(",")})`)
          : refuse("smallest, wanted and largest are needed");
      }
      return within(of.css, lengthCss(of, value));
    }
    case "number":
      return within(of.css, `${thousandths(whole(value, of.min, of.max))}${of.unit ?? ""}`);
    case "whole":
      return within(of.css, `${whole(value, of.min, of.max)}${of.unit ?? ""}`);
    case "list": {
      if (!Array.isArray(value)) {
        refuse("not a list");
      }
      const template = own(of.css, String(value.length)) ?? refuse("not a number of values this takes");
      return value.reduce<string>((out, item, index) => fill(out, String(index), css(table, of.of, item)), template);
    }
    case "layers": {
      if (!Array.isArray(value) || value.length < (of.min ?? 1) || value.length > of.max) {
        refuse("too few or too many layers");
      }
      const early = value.slice(0, -1);
      if (early.some((layer) => isObject(layer) && of.last_only?.some((name) => Object.hasOwn(layer, name)))) {
        refuse("this layer may only be the last");
      }
      return value.map((layer) => css(table, of.of, layer)).join(of.join);
    }
    case "record": {
      if (!isObject(value) || Object.keys(value).some((name) => !Object.hasOwn(of.fields, name))) {
        refuse("an unknown value");
      }
      return Object.entries(of.fields).reduce((out, [name, field]) => {
        const text = Object.hasOwn(value, name) ? css(table, field.value, value[name]) : (field.default ?? refuse("a value is missing"));
        return fill(out, name, text);
      }, of.css);
    }
    case "one_of": {
      const [entry, more] = isObject(value) ? Object.entries(value) : [];
      if (entry === undefined || more !== undefined) {
        refuse("exactly one form is needed");
      }
      return css(table, own(of.variants, entry[0]) ?? refuse("an unknown form"), entry[1]);
    }
  }
}

/** `value` of `property` as its declarations. */
export function declaration(table: Table, property: Property, value: unknown): string {
  try {
    return within(property.css, css(table, property.value, value));
  } catch (error) {
    throw error instanceof Refusal ? new Refusal(property.name, error.reason) : error;
  }
}
