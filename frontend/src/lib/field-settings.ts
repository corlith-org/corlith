import type { FieldDefinition } from "../types/contract";
import type { JsonValue } from "../types/json";
import { toJson } from "./fields";
import { messageId } from "./messages";

/** A field definition as edited in the subtype form (settings as JSON). */
export type EditableField = Omit<FieldDefinition, "settings"> & { settings: Record<string, JsonValue> };

/** Built-in field types without settings. */
const NO_SETTINGS = new Set(["long_text", "boolean", "datetime", "email", "url", "json"]);
/** What happens to a reference when its target is deleted (`on_delete`). */
export const ON_DELETE_OPTIONS = [
  { value: "restrict", label: messageId("admin-structure-ondelete-restrict") },
  { value: "set_null", label: messageId("admin-structure-ondelete-set-null") },
  { value: "cascade", label: messageId("admin-structure-ondelete-cascade") },
];
const ON_DELETE = new Set(ON_DELETE_OPTIONS.map((option) => option.value));

/** Built-in field types with a dedicated settings editor. */
const STRUCTURED_SETTINGS = new Set(["text", "integer", "decimal", "list", "entity_reference", "file", "image"]);

export type SettingsKind = "none" | "structured" | "json";

/** How the settings of a field type are edited; unknown (custom) types get a JSON editor. */
export function settingsKind(fieldType: string): SettingsKind {
  if (NO_SETTINGS.has(fieldType)) {
    return "none";
  }
  return STRUCTURED_SETTINGS.has(fieldType) ? "structured" : "json";
}

export function toEditable(field: FieldDefinition): EditableField {
  const settings = toJson(field.settings);
  return {
    ...field,
    settings: typeof settings === "object" && settings !== null && !Array.isArray(settings) ? settings : {},
  };
}

export function newField(): EditableField {
  return { name: "", label: "", description: "", field_type: "text", required: false, cardinality: 1, settings: {} };
}

const cleanList = (value: JsonValue | undefined): string[] =>
  Array.isArray(value)
    ? value.filter((item): item is string => typeof item === "string").map((item) => item.trim()).filter((item) => item !== "")
    : [];

/**
 * The settings to submit: only the keys the type accepts (the server rejects unknown ones),
 * with blank numbers dropped and list entries trimmed.
 */
export function cleanSettings(field: EditableField): Record<string, JsonValue> {
  const s = field.settings;
  const numbers = (...keys: string[]): Record<string, JsonValue> => {
    const out: Record<string, JsonValue> = {};
    for (const key of keys) {
      const value = s[key];
      if (typeof value === "number") {
        out[key] = value;
      }
    }
    return out;
  };
  switch (field.field_type) {
    case "text":
      return numbers("max_length");
    case "integer":
    case "decimal":
      return numbers("min", "max");
    case "list":
      return { allowed_values: cleanList(s.allowed_values) };
    case "file":
    case "image": {
      const types = cleanList(s.allowed_types);
      return {
        ...(types.length === 0 ? {} : { allowed_types: types }),
        ...numbers(...(field.field_type === "image" ? ["max_size", "max_width", "max_height"] : ["max_size"])),
        ...(field.field_type === "image" && typeof s.alt_required === "boolean" ? { alt_required: s.alt_required } : {}),
      };
    }
    case "entity_reference": {
      const target = typeof s.target_type === "string" ? s.target_type.trim() : "";
      const onDelete = typeof s.on_delete === "string" && ON_DELETE.has(s.on_delete) ? s.on_delete : "restrict";
      return {
        ...(target === "" ? {} : { target_type: target }),
        target_subtypes: cleanList(s.target_subtypes),
        on_delete: onDelete,
      };
    }
    default:
      return settingsKind(field.field_type) === "none" ? {} : s;
  }
}
