/** The answers of a form while it is filled in. The server decides again (`Form::accept`). */
import { visibleLabel } from "../../lib/sensitive";
import { isRecord, list, number, records, sitePath, text, type Untrusted } from "./values";
import { writeNumber } from "../../lib/written";

export type Pair = readonly [name: string, value: string];

export interface Option {
  value: string;
  label: string;
}

export interface Condition {
  field: string;
  is: string;
  value: string;
}

/** A picture of the site, or the lines of one of its icons (the host adds them to the name). */
export interface Mark {
  picture: string | null;
  lines: string;
}

/** How a field is drawn: names of the SDK's `Layout`, or empty. */
export interface Layout {
  width: string;
  size: string;
  arrange: string;
  labelHidden: boolean;
}

export interface FieldSpec {
  name: string;
  label: string;
  description: string;
  placeholder: string;
  required: boolean;
  kind: string;
  input: Untrusted;
  options: Option[];
  conditions: Condition[];
  layout: Layout;
  /** Shown and not to be changed: always the plugin's own value. */
  readonly: boolean;
  searchable: boolean;
  count: boolean;
  suggest: boolean;
  step: number | undefined;
  /** What stands beside an option, by its value. */
  marks: ReadonlyMap<string, Mark>;
  links: { text: string; href: unknown }[];
  /** The fields of a `repeat`. */
  fields: FieldSpec[];
}

const oneOf = (value: unknown, names: readonly string[]): string => (names.includes(text(value)) ? text(value) : "");

function layoutOf(value: unknown): Layout {
  const given = isRecord(value) ? value : {};
  return {
    width: oneOf(given.width, ["half", "third", "two_thirds"]),
    size: oneOf(given.size, ["small", "medium"]),
    arrange: oneOf(given.arrange, ["inline", "two", "three"]),
    labelHidden: given.label_hidden === true,
  };
}

const LINES = /^[\dMmLlHhVvCcSsAaZz .-]{1,2000}$/;

function marksOf(value: unknown): Map<string, Mark> {
  const marks = new Map<string, Mark>();
  for (const [option, mark] of Object.entries(isRecord(value) ? value : {})) {
    if (isRecord(mark)) {
      const lines = text(mark.lines);
      marks.set(option, { picture: sitePath(mark.picture), lines: LINES.test(lines) ? lines : "" });
    }
  }
  return marks;
}

// Field names become keys of the submitted body: the SDK's rule, which also excludes
// `__proto__` and friends.
const FIELD_NAME = /^[a-z][a-z0-9_]{0,63}$/;

export function fieldSpecs(fields: unknown): FieldSpec[] {
  const seen = new Set<string>();
  const specs: FieldSpec[] = [];
  for (const field of records(fields)) {
    const name = text(field.name);
    if (!FIELD_NAME.test(name) || seen.has(name)) {
      continue;
    }
    seen.add(name);
    const input = typeof field.input === "object" && field.input !== null ? (field.input as Untrusted) : {};
    const kind = text(input.kind);
    specs.push({
      name,
      // A note may be without a title.
      label: visibleLabel(text(field.label)) || (kind === "note" ? "" : name),
      description: text(field.description),
      placeholder: text(field.placeholder),
      required: field.required === true,
      kind,
      input,
      options: records(input.options).map((option) => ({ value: text(option.value), label: text(option.label) || text(option.value) })),
      conditions: records(field.show_if).map((condition) => ({
        field: text(condition.field),
        is: text(condition.is),
        value: text(condition.value),
      })),
      layout: layoutOf(field.layout),
      readonly: field.readonly === true,
      searchable: field.searchable === true,
      count: field.count === true,
      suggest: field.suggest === true,
      step: number(field.step),
      marks: marksOf(field.marks),
      links: records(field.links).map((link) => ({ text: text(link.text), href: link.href })),
      fields: kind === "repeat" ? fieldSpecs(input.fields).filter((inner) => inner.kind !== "repeat") : [],
    });
  }
  return specs;
}

const numeric = (value: string | undefined): number | null => {
  const parsed = value === undefined || value.trim() === "" ? Number.NaN : Number(value);
  return Number.isNaN(parsed) ? null : parsed;
};

function holds(condition: Condition, pairs: readonly Pair[]): boolean {
  const given = pairs.filter(([name, value]) => name === condition.field && value !== "").map(([, value]) => value);
  const first = numeric(given[0]);
  const limit = numeric(condition.value);
  switch (condition.is) {
    case "equal":
      return given.includes(condition.value);
    case "not_equal":
      return !given.includes(condition.value);
    case "at_least":
      return first !== null && limit !== null && first >= limit;
    case "at_most":
      return first !== null && limit !== null && first <= limit;
    case "filled":
      return given.length > 0;
    case "empty":
      return given.length === 0;
    default:
      return false;
  }
}

/** The answers that count, and the names of the fields shown for them (`shown_values`). */
export function shown(fields: readonly FieldSpec[], pairs: readonly Pair[]): { names: Set<string>; pairs: Pair[] } {
  const names = new Set<string>();
  const counted: Pair[] = [];
  for (const field of fields) {
    // Conditions look only at fields before this one that are shown themselves.
    if (!field.conditions.every((condition) => holds(condition, counted))) {
      continue;
    }
    names.add(field.name);
    const nested = `${field.name}.`;
    counted.push(...pairs.filter(([name]) => name === field.name || (field.kind === "repeat" && name.startsWith(nested))));
  }
  return { names, pairs: counted };
}

/** What a total comes to in minor units; `null` when an answer has no price. */
export function totalOf(total: Untrusted, pairs: readonly Pair[]): number | null {
  let sum = number(total.base) ?? 0;
  for (const term of records(total.terms)) {
    const prices = typeof term.prices === "object" && term.prices !== null ? (term.prices as Untrusted) : {};
    const priced = Object.keys(prices).length > 0;
    for (const [name, value] of pairs) {
      if (name !== term.field || value === "") {
        continue;
      }
      if (priced) {
        const price = Object.hasOwn(prices, value) ? number(prices[value]) : undefined;
        if (price === undefined) {
          return null;
        }
        sum += price;
      } else if (/^\d+$/.test(value)) {
        sum += (number(term.each) ?? 0) * Number(value);
      } else {
        return null;
      }
    }
  }
  return Number.isSafeInteger(sum) ? sum : null;
}

/** `minor` units of `currency` as an amount in `lang`. */
export function money(minor: number, currency: string, lang: string): string {
  try {
    const options = { style: "currency", currency } as const;
    // Asked for the currency's digits only.
    const digits = new Intl.NumberFormat(lang, options).resolvedOptions().maximumFractionDigits ?? 2;
    return writeNumber(minor / 10 ** digits, lang, options);
  } catch {
    return `${String(minor)} ${currency}`;
  }
}

/** What was filled in before an answer was refused (`forms::earlier`). */
export type Earlier = Readonly<Record<string, unknown>> | null;

/** The values `name` starts with: those sent before, else the plugin's own. */
export function starting(earlier: Earlier, name: string, own: readonly string[]): string[] {
  if (earlier === null) {
    return [...own];
  }
  const value = Object.hasOwn(earlier, name) ? earlier[name] : undefined;
  return Array.isArray(value) ? value.filter((item) => typeof item === "string") : typeof value === "string" ? [value] : [];
}

/** The plugin's own value of a field, as a form would send it. */
export function ownValues(field: FieldSpec): string[] {
  const { input } = field;
  switch (field.kind) {
    case "checkbox":
      return input.checked === true ? ["true"] : [];
    case "checkboxes":
      return list(input.values).filter((value) => typeof value === "string");
    case "range":
      // A slider always stands somewhere.
      return [String(number(input.value) ?? number(input.min) ?? 0)];
    case "connection":
    case "note":
      return [];
    case "number":
    case "rating":
      return number(input.value) === undefined ? [] : [String(input.value)];
    case "select": {
      // A required choice has no empty option: the browser sends the first.
      const value = text(input.value);
      return value === "" && field.required ? [field.options[0]?.value ?? ""] : [value];
    }
    case "file":
    case "signature":
    case "repeat":
      return [];
    default:
      return [text(input.value)];
  }
}

/** What `field` starts with, sent as `name`: what was sent before, unless nobody can change it. */
export const startingOf = (field: FieldSpec, earlier: Earlier, name: string): string[] => starting(field.readonly || field.kind === "hidden" ? null : earlier, name, ownValues(field));

/** Whether `field` starts with an answer that says something: what is filtered by it is. */
export function inUse(field: FieldSpec, earlier: Earlier): boolean {
  if (earlier === null && field.kind === "range") {
    const value = number(field.input.value);
    return value !== undefined && value !== number(field.input.min);
  }
  return starting(earlier, field.name, ownValues(field)).some((value) => value !== "");
}

/** The numbers of the entries of a repeated field that were sent before. */
export function entriesSent(earlier: Earlier, name: string): number {
  let most = 0;
  for (const key of Object.keys(earlier ?? {})) {
    const [top, at] = key.split(".");
    if (top === name && at !== undefined && /^\d{1,2}$/.test(at)) {
      most = Math.max(most, Number(at) + 1);
    }
  }
  return most;
}

/** The answers a form starts with. */
export function initialPairs(fields: readonly FieldSpec[], earlier: Earlier): Pair[] {
  return fields.flatMap((field) => {
    if (field.kind === "repeat") {
      return Array.from({ length: entriesSent(earlier, field.name) }, (_, at) =>
        field.fields.flatMap((inner) => {
          const name = `${field.name}.${String(at)}.${inner.name}`;
          return startingOf(inner, earlier, name).map((value) => [name, value] as const);
        }),
      ).flat();
    }
    return startingOf(field, earlier, field.name).map((value) => [field.name, value] as const);
  });
}

/** The answers in `form` as it stands, those of fields not shown included. */
export function readPairs(form: HTMLFormElement): Pair[] {
  const pairs: Pair[] = [];
  for (const element of Array.from(form.elements)) {
    if (element instanceof HTMLInputElement) {
      if ((element.type === "checkbox" || element.type === "radio") && !element.checked) {
        continue;
      }
      if (element.name !== "") {
        pairs.push([element.name, element.value]);
      }
    } else if ((element instanceof HTMLSelectElement || element instanceof HTMLTextAreaElement) && element.name !== "") {
      pairs.push([element.name, element.value]);
    }
  }
  return pairs;
}
