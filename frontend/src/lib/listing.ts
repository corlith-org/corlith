/** Pure helpers of the listing editor: the criteria tree, typed values and the defaults. */
import type { JsonValue } from "../types/json";
import type {
  ListingCondition,
  ListingCriterion,
  ListingDefinition,
  ListingFieldKind,
  ListingFieldOption,
  ListingFigure,
  ListingGroupsDefinition,
  ListingOn,
  ListingOp,
  ListingOptions,
  ListingShownField,
} from "../types/contract";

/** Where a criterion is: its index in the top-level items, then in each group's. */
export type CriterionPath = readonly number[];

/** `items` with the criterion at `path` replaced by `update(it)`. */
export function updateAt(items: readonly ListingCriterion[], path: CriterionPath, update: (criterion: ListingCriterion) => ListingCriterion): ListingCriterion[] {
  const [head, ...rest] = path;
  return items.map((item, index) => {
    if (index !== head) {
      return item;
    }
    if (rest.length === 0) {
      return update(item);
    }
    return item.kind === "group" ? { ...item, items: updateAt(item.items, rest, update) } : item;
  });
}

/** `items` without the criterion at `path`. */
export function removeAt(items: readonly ListingCriterion[], path: CriterionPath): ListingCriterion[] {
  const [head, ...rest] = path;
  if (rest.length === 0) {
    return items.filter((_, index) => index !== head);
  }
  return items.map((item, index) => (index === head && item.kind === "group" ? { ...item, items: removeAt(item.items, rest) } : item));
}

/** How many criteria there are, groups and their contents included. */
export function countCriteria(items: readonly ListingCriterion[]): number {
  return items.reduce((sum, item) => sum + 1 + (item.kind === "group" ? countCriteria(item.items) : 0), 0);
}

/** The error key of the criterion at `path` (`criteria.items.0.items.1`). */
export function criterionKey(path: CriterionPath): string {
  return `criteria.items.${path.join(".items.")}`;
}

/** The fields of the chosen subtypes of `entity_type`, each once (first definition wins). */
export function fieldsOf(options: ListingOptions, entityType: string, subtypes: readonly string[]): ListingFieldOption[] {
  const type = options.entity_types.find((candidate) => candidate.name === entityType);
  const seen = new Map<string, ListingFieldOption>();
  for (const subtype of type?.subtypes ?? []) {
    if (!subtypes.includes(subtype.name)) {
      continue;
    }
    for (const field of subtype.fields) {
      if (!seen.has(field.name)) {
        seen.set(field.name, field);
      }
    }
  }
  return [...seen.values()];
}

/** A reference field a listing may look through, with the fields of the items it names. */
export interface Followed {
  name: string;
  label: string;
  fields: ListingFieldOption[];
}

/** The reference fields among `fields` that lead to items a listing may look at. */
export function followedBy(options: ListingOptions, fields: readonly ListingFieldOption[]): Followed[] {
  return fields.flatMap(({ name, label, target }) => {
    if (target === null) {
      return [];
    }
    const type = options.entity_types.find((candidate) => candidate.name === target.entity_type);
    const subtypes = target.subtypes.length > 0 ? target.subtypes : (type?.subtypes ?? []).map((subtype) => subtype.name);
    return [{ name, label, fields: fieldsOf(options, target.entity_type, subtypes) }];
  });
}

/** Whether two shown fields are the same column. */
export function sameField(one: ListingShownField, other: ListingShownField): boolean {
  if (typeof one === "string" || typeof other === "string") {
    return one === other;
  }
  return one.through === other.through && one.field === other.field;
}

export const FIGURES: readonly ListingFigure[] = ["count", "sum", "average", "minimum", "maximum"];

export function groupable(field: ListingFieldOption): boolean {
  return field.groupable && (field.kind !== "reference" || field.target !== null);
}

/** The figures that can be made of `field`: dates have an earliest and a latest only. */
export function figuresOf(field: ListingFieldOption): ListingFigure[] {
  if (field.multiple) {
    return [];
  }
  switch (field.kind) {
    case "integer":
    case "number":
      return ["sum", "average", "minimum", "maximum"];
    case "datetime":
      return ["minimum", "maximum"];
    default:
      return [];
  }
}

export function measurable(field: ListingFieldOption): boolean {
  return figuresOf(field).length > 0;
}

/** Groups by `field` as a listing starts with them: by name, each with how many items it has. */
export function newGroups(field: ListingFieldOption): ListingGroupsDefinition {
  return { field: field.name, layout: "table", totals: [{ of: "count" }], order: "name", descending: false, limit: 50 };
}

/** The presentations every chosen subtype has (`summary` and `full` always). */
export function presentationsOf(options: ListingOptions, entityType: string, subtypes: readonly string[]): string[] {
  const type = options.entity_types.find((candidate) => candidate.name === entityType);
  const chosen = (type?.subtypes ?? []).filter((subtype) => subtypes.includes(subtype.name));
  if (chosen.length === 0) {
    return ["summary", "full"];
  }
  const [first, ...others] = chosen;
  return (first?.presentations ?? []).filter((name) => others.every((subtype) => subtype.presentations.includes(name)));
}

/** The operators a condition on `on` (and, for a field, its kind) takes. */
export function operatorsFor(options: ListingOptions, on: ListingOn, field: ListingFieldOption | undefined): ListingOp[] {
  if (on === "field") {
    return field?.operators ?? [];
  }
  return options.properties.find((property) => property.name === on)?.operators ?? [];
}

/** How a value is entered: by the property or field kind and the operator. */
export type ValueInput = "none" | "days" | "boolean" | "number" | "integer" | "datetime" | "language" | "list" | "text";

export function valueInput(on: ListingOn, kind: ListingFieldKind | undefined, op: ListingOp): ValueInput {
  if (op === "is_null" || op === "is_not_null" || op === "upcoming") {
    return "none";
  }
  if (op === "within_days") {
    return "days";
  }
  if (op === "in") {
    return "list";
  }
  if (on === "published" || kind === "boolean") {
    return "boolean";
  }
  if (on === "created" || on === "updated" || kind === "datetime") {
    return "datetime";
  }
  if (on === "language") {
    return "language";
  }
  if (kind === "integer") {
    return "integer";
  }
  if (kind === "number") {
    return "number";
  }
  return "text";
}

/** A starting value for `input`. */
export function defaultValue(input: ValueInput): JsonValue | undefined {
  switch (input) {
    case "none":
      return undefined;
    case "days":
      return 30;
    case "boolean":
      return true;
    case "number":
    case "integer":
      return 0;
    case "list":
      return [];
    case "language":
      return "page";
    default:
      return "";
  }
}

/** A list value typed from text: comma-separated, numbers for a number field. */
export function listFromText(text: string, kind: ListingFieldKind | undefined): JsonValue[] {
  const parts = text
    .split(",")
    .map((part) => part.trim())
    .filter((part) => part !== "");
  if (kind === "integer" || kind === "number") {
    return parts.map((part) => {
      const number = Number(part);
      return Number.isFinite(number) ? number : part;
    });
  }
  return parts;
}

/** A list value as text. */
export function listToText(value: JsonValue | undefined): string {
  return Array.isArray(value) ? value.map((item) => (typeof item === "string" ? item : JSON.stringify(item))).join(", ") : "";
}

/** A new condition, its operator and value suited to `on` (and `field`). */
export function newCondition(options: ListingOptions, on: ListingOn, field: ListingFieldOption | undefined): ListingCondition {
  const op = operatorsFor(options, on, field)[0] ?? "eq";
  const value = defaultValue(valueInput(on, field?.kind, op));
  const condition: ListingCondition = { kind: "condition", on, op };
  if (on === "field" && field !== undefined) {
    condition.field = field.name;
  }
  if (value !== undefined) {
    condition.value = value;
  }
  return condition;
}

/** The operators a visitor filter on `on` (and a field's kind) may use. */
export function visitorOperators(on: ListingOn, field: ListingFieldOption | undefined): ListingOp[] {
  switch (on) {
    case "title":
      return ["contains"];
    case "author":
    case "language":
      return ["eq"];
    case "created":
    case "updated":
      return ["gte", "lte"];
    case "published":
      return [];
    case "field": {
      const offered: ListingOp[] = ["eq", "in", "contains", "gte", "lte"];
      return offered.filter((op) => field?.operators.includes(op) === true);
    }
  }
}

/** Choices written one a line: `value` or `value: label`. */
export function choicesFromText(text: string): { value: string; label: string }[] {
  return text
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line !== "")
    .map((line) => {
      const at = line.indexOf(":");
      if (at === -1) {
        return { value: line, label: line };
      }
      const value = line.slice(0, at).trim();
      const label = line.slice(at + 1).trim();
      return { value, label: label === "" ? value : label };
    });
}

export function choicesToText(choices: readonly { value: string; label: string }[]): string {
  return choices.map((choice) => (choice.label === choice.value ? choice.value : `${choice.value}: ${choice.label}`)).join("\n");
}

/** A new listing: published items of nothing yet, ten a page, in `summary`. */
export function emptyListing(options: ListingOptions): ListingDefinition {
  return {
    name: "",
    label: "",
    description: "",
    entity_type: options.entity_types[0]?.name ?? "content",
    subtypes: [],
    criteria: { match: "all", items: [{ kind: "condition", on: "published", op: "eq", value: true }] },
    sort: [],
    page_size: 10,
    paging: "pages",
    visitor_filters: [],
    visitor_sorts: [],
    show: { style: "presentation" },
    empty_text: "",
    api: false,
  };
}

/** A unique key from `base` among `taken` (`q`, `q_2`, …). */
export function uniqueKey(base: string, taken: readonly string[]): string {
  if (!taken.includes(base)) {
    return base;
  }
  let number = 2;
  while (taken.includes(`${base}_${String(number)}`)) {
    number += 1;
  }
  return `${base}_${String(number)}`;
}

/** `value` without its `key` (an optional member left out of what is sent). */
export function without<T extends object, K extends keyof T>(value: T, key: K): Omit<T, K> {
  return Object.fromEntries(Object.entries(value).filter(([name]) => name !== key)) as Omit<T, K>;
}
