import type { Subtype, Entity, FieldDefinition, OfferedComponent } from "../types/contract";
import type { JsonValue } from "../types/json";

/** Whether the field stores an array of values. */
export function isMultiple(field: FieldDefinition): boolean {
  return field.cardinality !== 1;
}

/** Whether another value may be added to a multi-valued field holding `count` values. */
export function canAddValue(field: FieldDefinition, count: number): boolean {
  return field.cardinality === null || count < field.cardinality;
}

/** The value a freshly added (or unset) item of this field starts with. */
export function emptyValue(field: FieldDefinition): JsonValue {
  switch (field.field_type) {
    case "boolean":
      return false;
    case "integer":
    case "decimal":
    case "json":
    case "formatted_text":
    case "file":
    case "image":
      return null;
    case "text":
    case "long_text":
    case "datetime":
    case "email":
    case "url":
    case "list":
    case "entity_reference":
      return "";
    default:
      // Custom field types are edited as JSON.
      return null;
  }
}

/** Convert untrusted `unknown` data into a JSON value (dropping what JSON cannot hold). */
export function toJson(value: unknown): JsonValue {
  if (value === null || typeof value === "string" || typeof value === "boolean") {
    return value;
  }
  if (typeof value === "number") {
    return Number.isFinite(value) ? value : null;
  }
  if (Array.isArray(value)) {
    return value.map(toJson);
  }
  if (typeof value === "object") {
    const out: Record<string, JsonValue> = {};
    for (const [key, item] of Object.entries(value)) {
      if (item !== undefined && typeof item !== "function") {
        out[key] = toJson(item);
      }
    }
    return out;
  }
  return null;
}

/** The editable value of one field, from a stored value (or its absence). */
export function initialValue(field: FieldDefinition, stored: unknown): JsonValue {
  if (isMultiple(field)) {
    const items = Array.isArray(stored)
      ? stored.map(toJson)
      : stored === undefined || stored === null
        ? []
        : [toJson(stored)];
    return items.length > 0 ? items : [emptyValue(field)];
  }
  return stored === undefined || stored === null ? emptyValue(field) : toJson(stored);
}

/** Editable values for every field of `subtype`, taken from `entity` when editing. */
export function initialValues(subtype: Subtype, entity: Entity | null): Record<string, JsonValue> {
  const values: Record<string, JsonValue> = {};
  for (const field of subtype.fields) {
    // Own properties only: a field named `constructor` is not an inherited member (Z11).
    const stored = entity !== null && Object.hasOwn(entity.fields, field.name) ? entity.fields[field.name] : undefined;
    values[field.name] = initialValue(field, stored);
  }
  return values;
}

/** Blank: an empty string, `null`, or formatted text whose source is empty. */
const isBlank = (value: JsonValue): boolean =>
  value === "" ||
  value === null ||
  (typeof value === "object" && !Array.isArray(value) && typeof value.format === "string" && value.value === "");

/**
 * The value to submit for one field: blank single values become `null`, blank items of a
 * multi-valued field are dropped.
 */
export function submitValue(field: FieldDefinition, value: JsonValue): JsonValue {
  if (isMultiple(field)) {
    const items = Array.isArray(value) ? value : [value];
    return items.filter((item) => !isBlank(item));
  }
  return isBlank(value) ? null : value;
}

/** Submit values for every field of `subtype`. */
export function submitValues(subtype: Subtype, values: Record<string, JsonValue>): Record<string, JsonValue> {
  const out: Record<string, JsonValue> = {};
  for (const field of subtype.fields) {
    out[field.name] = submitValue(field, (Object.hasOwn(values, field.name) ? values[field.name] : undefined) ?? emptyValue(field));
  }
  return out;
}

/** A string setting, if present. */
export function stringSetting(field: FieldDefinition, key: string): string | undefined {
  const value = field.settings[key];
  return typeof value === "string" ? value : undefined;
}

/** A numeric setting, if present. */
export function numberSetting(field: FieldDefinition, key: string): number | undefined {
  const value = field.settings[key];
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

/** A list-of-strings setting (non-strings are ignored). */
export function stringListSetting(field: FieldDefinition, key: string): string[] {
  const value = field.settings[key];
  return Array.isArray(value) ? value.filter((item): item is string => typeof item === "string") : [];
}

/** The offered components in order, grouped into their sections where the first of a section is. */
export function grouped(components: readonly OfferedComponent[]): ({ section: null; component: OfferedComponent } | { section: string; components: OfferedComponent[] })[] {
  const out: ({ section: null; component: OfferedComponent } | { section: string; components: OfferedComponent[] })[] = [];
  for (const component of components) {
    if (component.section === null) {
      out.push({ section: null, component });
      continue;
    }
    const existing = out.find((entry) => entry.section === component.section);
    if (existing !== undefined && existing.section !== null) {
      existing.components.push(component);
    } else {
      out.push({ section: component.section, components: [component] });
    }
  }
  return out;
}

