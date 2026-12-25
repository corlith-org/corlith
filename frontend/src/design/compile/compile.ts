/**
 * A design as a stylesheet, for the canvas: the same as `crates/corlith-design/src/compile.rs`,
 * byte for byte (class names included), so what is drawn while editing is what is served. Runs
 * without a request, so a slider can move a look at every step. The server compiles again and
 * decides; nothing made here is stored.
 */
import source from "../../../../crates/corlith-design/properties.json" with { type: "json" };
import { sha256 } from "./sha256.ts";
import { dashed, declaration, isName, isObject, keyed, own, Refusal, type Device, type JsonObject, type Table } from "./table.ts";

export { Refusal } from "./table.ts";
export type { Device, Property, Table } from "./table.ts";

export const TABLE = source as unknown as Table;

/** A compiled page. */
export interface Compiled {
  css: string;
  /** The first 16 hex digits of the SHA-256 of `css`: the sheet's name. */
  fingerprint: string;
  /** The class of the page itself (`design.page.styles`). */
  page: string | null;
  /** Part id → area → class names, for the parts that have any. Neither object inherits anything: an id may be `__proto__`. */
  classes: Record<string, Record<string, string[]>>;
}

const STATES = ["hover", "focus", "active", "selected"] as const;
type State = (typeof STATES)[number];
const SELECTED = '&[aria-selected="true"]~,&[aria-current="page"]~,&[aria-expanded="true"]~,&[aria-pressed="true"]~,[open] > &~';
const WIDE = "wide";
const BASE32 = "abcdefghijklmnopqrstuvwxyz234567";

function object(value: unknown, at: string): JsonObject {
  if (!isObject(value)) {
    throw new Refusal(at, "not an object");
  }
  return value;
}

function list(value: unknown, at: string): unknown[] {
  if (!Array.isArray(value)) {
    throw new Refusal(at, "not a list");
  }
  return value;
}

/** Names in the order of their characters' codes (as the server sorts), not the language's. */
function byCode(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

/** Ten characters of base 32 (RFC 4648, lower case) of the SHA-256: fifty bits. */
function shortName(text: string): string {
  let bits = 0;
  let held = 0;
  let out = "";
  for (const byte of sha256(text)) {
    bits = (bits << 8) | byte;
    held += 8;
    while (held >= 5 && out.length < 10) {
      held -= 5;
      out += BASE32.charAt((bits >> held) & 31);
    }
    if (out.length === 10) {
      break;
    }
    bits &= 31;
  }
  return out;
}

export function fingerprint(css: string): string {
  return Array.from(sha256(css).slice(0, 8), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** Devices in the order their rules are written: wider screens upwards, then narrower ones downwards. */
function ordered(devices: readonly Device[]): [string, string][] {
  const up = devices.flatMap(({ name, min, max }) => (min !== undefined && max === undefined ? [{ name, at: min }] : []));
  const down = devices.flatMap(({ name, min, max }) => (max !== undefined && min === undefined ? [{ name, at: max }] : []));
  up.sort((a, b) => a.at - b.at || byCode(a.name, b.name));
  down.sort((a, b) => b.at - a.at || byCode(b.name, a.name));
  return [
    ...up.map(({ name, at }): [string, string] => [name, `(min-width:${at}px)`]),
    ...down.map(({ name, at }): [string, string] => [name, `(max-width:${at}px)`]),
  ];
}

/** Each device's own range of widths, for hiding on that device alone. */
function ranges(devices: readonly Device[]): [string, string][] {
  const lower = devices.flatMap(({ name, min, max }) => (max !== undefined && min === undefined ? [{ name, max }] : []));
  lower.sort((a, b) => a.max - b.max || byCode(a.name, b.name));
  const limits: { name: string; from: number }[] = [];
  let from = 0;
  for (const { name, max } of lower) {
    limits.push({ name, from });
    from = max + 1;
  }
  limits.push({ name: WIDE, from });
  limits.push(...devices.flatMap(({ name, min, max }) => (min !== undefined && max === undefined ? [{ name, from: min }] : [])));
  limits.sort((a, b) => a.from - b.from || byCode(a.name, b.name));
  return limits.map(({ name, from: start }, index) => {
    const next = limits[index + 1]?.from;
    const tests = [...(start === 0 ? [] : [`(min-width:${start}px)`]), ...(next === undefined ? [] : [`(max-width:${Math.max(next - 1, 0)}px)`])];
    return [name, tests.length === 0 ? "all" : tests.join(" and ")];
  });
}

/** The declarations of `look`, in the table's order; `focusOnly` leaves out what could hide the focus ring. */
function declarations(table: Table, look: JsonObject, state: State | null, focusOnly: boolean): string {
  const known = new Set(table.properties.map((property) => property.name));
  for (const name of Object.keys(look)) {
    if (!known.has(name) && !(state !== null && name === "at")) {
      throw new Refusal(name, "no such property");
    }
  }
  const out: string[] = [];
  for (const property of table.properties) {
    if (!Object.hasOwn(look, property.name)) {
      continue;
    }
    if (state !== null && property.states === false) {
      throw new Refusal(property.name, "does not differ by state");
    }
    if (state === "focus" && property.focus === false) {
      throw new Refusal(property.name, "could hide the focus ring");
    }
    const text = declaration(table, property, look[property.name]);
    if (property.focus !== false || !focusOnly) {
      out.push(text);
    }
  }
  return out.join(";");
}

/** The rules of `look` in `state`, `&` standing for the class and `~` for what of the element has the look. */
function stateRules(table: Table, look: JsonObject, state: State | null): string {
  const all = declarations(table, look, state, false);
  if (all === "") {
    return "";
  }
  switch (state) {
    case null:
      return `&~{${all}}`;
    case "hover": {
      // Whatever pointing at a part shows, reaching it by keyboard shows too, except what could
      // hide the focus ring.
      const focus = declarations(table, look, state, true);
      if (focus === all) {
        return `&:hover~,&:focus-visible~{${all}}`;
      }
      return focus === "" ? `&:hover~{${all}}` : `&:hover~{${all}}&:focus-visible~{${focus}}`;
    }
    case "focus":
      return `&:focus-visible~{${all}}`;
    case "active":
      return `&:active~{${all}}`;
    case "selected":
      return `${SELECTED}{${all}}`;
  }
}

/** The rules of `look` and of its devices. */
function lookRules(table: Table, look: unknown, at: unknown, state: State | null, devices: readonly [string, string][]): string {
  let out = look === undefined ? "" : stateRules(table, object(look, "look"), state);
  if (at !== undefined) {
    const looks = object(at, "at");
    // A device the site no longer has is left out, but its values are still checked.
    const rules = new Map(Object.entries(looks).map(([name, value]) => [name, stateRules(table, object(value, "at"), state)]));
    for (const [name, query] of devices) {
      const text = rules.get(name) ?? "";
      if (text !== "") {
        out += `@media ${query}{${text}}`;
      }
    }
  }
  return out;
}

/** Every rule of `area`, `&` standing for the class. */
function areaRules(table: Table, area: string, value: unknown, devices: readonly Device[]): string {
  const styles = object(value, "styles");
  for (const key of Object.keys(styles)) {
    if (key !== "base" && key !== "at" && !(STATES as readonly string[]).includes(key)) {
      throw new Refusal(key, "no such state");
    }
  }
  const order = ordered(devices);
  let out = lookRules(table, own(styles, "base"), own(styles, "at"), null, order);
  for (const state of STATES) {
    const look = own(styles, state);
    if (look !== undefined) {
      out += lookRules(table, look, own(object(look, state), "at"), state, order);
    }
  }
  // No text the table writes has a `~`.
  return out.replaceAll("~", own(table.pseudo, area) ?? "");
}

/** The class of a look's rules and its rules, ready for the sheet: what one change replaces. */
export interface LookClass {
  name: string;
  css: string;
}

function lookClass(rules: string): LookClass | null {
  if (rules === "") {
    return null;
  }
  const name = `d-${shortName(rules)}`;
  return { name, css: rules.replaceAll("&", `.${name}`) };
}

/** One part's looks by area (`design.parts.<id>`). */
export function compilePart(part: unknown, devices: readonly Device[], table: Table = TABLE): Record<string, LookClass> {
  const entry = object(part, "part");
  const given = own(entry, "styles");
  // `null` is not the same as left out, here as on the server.
  const styles = given === undefined ? {} : object(given, "styles");
  const rules = new Map(Object.entries(styles).map(([area, value]) => [area, areaRules(table, area, value, devices)]));
  const hideOn = own(entry, "hide_on");
  if (hideOn !== undefined) {
    const hidden = list(hideOn, "hide_on");
    for (const [name, query] of ranges(devices)) {
      if (hidden.includes(name)) {
        rules.set("self", `${rules.get("self") ?? ""}@media ${query}{&{display:none}}`);
      }
    }
  }
  const out = keyed<LookClass>();
  for (const [area, text] of rules) {
    const look = lookClass(text);
    if (look !== null) {
      out[area] = look;
    }
  }
  return out;
}

/** Compile `design` (the `design` of a composition) for a site with `devices`. */
export function compile(value: unknown, devices: readonly Device[] = TABLE.devices, table: Table = TABLE): Compiled {
  const design = object(value, "design");
  const sheet = new Map<string, string>();
  const add = (look: LookClass): string => {
    const known = sheet.get(look.name);
    if (known !== undefined && known !== look.css) {
      throw new Refusal(look.name, "two looks have one name");
    }
    sheet.set(look.name, look.css);
    return look.name;
  };
  const page = own(design, "page");
  const pageStyles = isObject(page) ? own(page, "styles") : undefined;
  const pageLook = pageStyles === undefined ? null : lookClass(areaRules(table, "self", pageStyles, devices));
  const classes: Compiled["classes"] = keyed();
  const parts = own(design, "parts");
  if (parts !== undefined) {
    for (const [id, part] of Object.entries(object(parts, "parts"))) {
      const areas = keyed<string[]>();
      const shared = isObject(part) ? own(part, "shared") : undefined;
      if (shared !== undefined) {
        const names = list(shared, id).map((name) => {
          if (!isName(name)) {
            throw new Refusal(id, "not a shared style");
          }
          return `s-${dashed(name)}`;
        });
        if (names.length > 0) {
          areas.self = names;
        }
      }
      for (const [area, look] of Object.entries(compilePart(part, devices, table))) {
        areas[area] = [...(areas[area] ?? []), add(look)];
      }
      if (Object.keys(areas).length > 0) {
        classes[id] = areas;
      }
    }
  }
  const pageClass = pageLook === null ? null : add(pageLook);
  const css = [...sheet.entries()]
    .sort(([a], [b]) => byCode(a, b))
    .map(([, text]) => text)
    .join("");
  return { css, fingerprint: fingerprint(css), page: pageClass, classes };
}

/** The site's shared styles, in the order of the site's list, later ones winning: `.s-<name>` each. */
export function compileShared(shared: unknown, devices: readonly Device[] = TABLE.devices, table: Table = TABLE): string {
  return list(shared, "shared")
    .map((value) => {
      const style = object(value, "shared");
      const name = own(style, "name");
      if (!isName(name)) {
        throw new Refusal("shared", "not a name");
      }
      const styles = own(style, "styles");
      return styles === undefined ? "" : areaRules(table, "self", styles, devices).replaceAll("&", `.s-${dashed(name)}`);
    })
    .join("");
}
