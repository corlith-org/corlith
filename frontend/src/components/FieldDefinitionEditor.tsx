import { useState } from "react";
import { useListKeys } from "../hooks/useListKeys";
import { moveItem, removeItem, replaceItem } from "../lib/array";
import { errorList } from "../lib/errors";
import { newField, ON_DELETE_OPTIONS, settingsKind, type EditableField } from "../lib/field-settings";
import { MACHINE_NAME_PATTERN, toMachineName } from "../lib/format";
import type { FieldTypeOption, ValidationErrors } from "../types/contract";
import type { JsonValue } from "../types/json";
import { Button } from "./Button";
import { CheckboxField, Field, FieldErrors } from "./Field";
import { JsonInput, NumberInput, Select, TextArea, TextInput } from "./inputs";
import { ReorderControls } from "./ReorderControls";

type CardinalityMode = "single" | "limited" | "unlimited";

const CARDINALITY_OPTIONS = [
  { value: "single", label: "Single value" },
  { value: "limited", label: "Limited number of values" },
  { value: "unlimited", label: "Unlimited" },
];

function cardinalityMode(cardinality: number | null): CardinalityMode {
  if (cardinality === null) {
    return "unlimited";
  }
  return cardinality === 1 ? "single" : "limited";
}

const strings = (value: JsonValue | undefined): string[] =>
  Array.isArray(value) ? value.filter((item): item is string => typeof item === "string") : [];
const num = (value: JsonValue | undefined): number | null => (typeof value === "number" ? value : null);
const str = (value: JsonValue | undefined): string => (typeof value === "string" ? value : "");

interface SettingsEditorProps {
  field: EditableField;
  id: string;
  onChange: (settings: Record<string, JsonValue>) => void;
  errors: string[];
}

/** Per-type settings: max length, min/max, allowed values, reference target, or raw JSON. */
function SettingsEditor({ field, id, onChange, errors }: SettingsEditorProps) {
  const s = field.settings;
  const set = (key: string, value: JsonValue) => {
    onChange({ ...s, [key]: value });
  };
  const kind = settingsKind(field.field_type);
  if (kind === "none") {
    return <FieldErrors id={undefined} errors={errors} />;
  }
  if (kind === "json") {
    return (
      <Field id={`${id}-settings`} label="Settings (JSON object)" errors={errors}>
        {(control) => (
          <JsonInput
            {...control}
            objectOnly
            rows={4}
            value={s}
            onValueChange={(value) => {
              onChange(typeof value === "object" && value !== null && !Array.isArray(value) ? value : {});
            }}
          />
        )}
      </Field>
    );
  }
  const numberField = (key: string, label: string, integer: boolean) => (
    <Field key={key} id={`${id}-${key}`} label={label}>
      {(control) => (
        <NumberInput
          {...control}
          integer={integer}
          min={key === "max_length" ? 1 : undefined}
          value={num(s[key])}
          onValueChange={(value) => {
            set(key, value);
          }}
        />
      )}
    </Field>
  );
  let body;
  switch (field.field_type) {
    case "text":
      body = numberField("max_length", "Maximum length", true);
      break;
    case "integer":
    case "decimal":
      body = (
        <>
          {numberField("min", "Minimum", field.field_type === "integer")}
          {numberField("max", "Maximum", field.field_type === "integer")}
        </>
      );
      break;
    case "list":
      body = (
        <Field id={`${id}-allowed_values`} label="Allowed values" description="One value per line." required>
          {(control) => (
            <TextArea
              {...control}
              value={strings(s.allowed_values).join("\n")}
              onValueChange={(text) => {
                set("allowed_values", text.split("\n"));
              }}
            />
          )}
        </Field>
      );
      break;
    case "file":
    case "image":
      body = (
        <>
          <Field
            id={`${id}-allowed_types`}
            label="Allowed types"
            description="One media type per line, such as image/png; leave empty for the site's list."
          >
            {(control) => (
              <TextArea
                {...control}
                value={strings(s.allowed_types).join("\n")}
                onValueChange={(text) => {
                  set("allowed_types", text.split("\n"));
                }}
              />
            )}
          </Field>
          {numberField("max_size", "Maximum size (bytes)", true)}
          {field.field_type === "image" && (
            <>
              {numberField("max_width", "Maximum width (pixels)", true)}
              {numberField("max_height", "Maximum height (pixels)", true)}
              <CheckboxField
                id={`${id}-alt_required`}
                label="Alternative text is required"
                checked={s.alt_required !== false}
                onCheckedChange={(checked) => {
                  set("alt_required", checked);
                }}
              />
            </>
          )}
        </>
      );
      break;
    default:
      body = (
        <>
          <Field id={`${id}-target_type`} label="Target entity type" required>
            {(control) => (
              <TextInput
                {...control}
                pattern={MACHINE_NAME_PATTERN}
                value={str(s.target_type)}
                onValueChange={(value) => {
                  set("target_type", value);
                }}
              />
            )}
          </Field>
          <Field id={`${id}-target_bundles`} label="Target bundles" description="Comma-separated; leave empty for any.">
            {(control) => (
              <TextInput
                {...control}
                value={strings(s.target_bundles).join(",")}
                onValueChange={(value) => {
                  set("target_bundles", value.split(","));
                }}
              />
            )}
          </Field>
          <Field
            id={`${id}-on_delete`}
            label="When the referenced item is deleted"
            description="Deleting is refused, the reference is removed (a new revision), or this item is deleted with it."
          >
            {(control) => (
              <Select
                {...control}
                value={str(s.on_delete) || "restrict"}
                options={ON_DELETE_OPTIONS}
                onValueChange={(value) => {
                  set("on_delete", value);
                }}
              />
            )}
          </Field>
        </>
      );
  }
  return (
    <div className="settings">
      {body}
      <FieldErrors id={undefined} errors={errors} />
    </div>
  );
}

export interface FieldDefinitionEditorProps {
  fields: EditableField[];
  onChange: (fields: EditableField[]) => void;
  fieldTypes: readonly FieldTypeOption[];
  /** Errors keyed `fields.<index>.<property>`. */
  errors: ValidationErrors;
}

/** Inline editor for a bundle's ordered field definitions. */
export function FieldDefinitionEditor({ fields, onChange, fieldTypes, errors }: FieldDefinitionEditorProps) {
  const list = useListKeys(fields.length);
  // Fields added in this session: their machine name is editable (existing names are fixed,
  // since renaming would orphan stored values).
  const [added, setAdded] = useState<ReadonlySet<string>>(new Set());
  const typeOptions = fieldTypes.map((type) => ({ value: type.name, label: type.label }));
  const update = (index: number, patch: Partial<EditableField>) => {
    const current = fields[index];
    if (current) {
      onChange(replaceItem(fields, index, { ...current, ...patch }));
    }
  };
  return (
    <div className="field-editor">
      {fields.length === 0 && <p className="empty-state">This bundle has no fields yet.</p>}
      <ol className="field-editor__list">
        {fields.map((field, index) => {
          const key = list.keys[index] ?? String(index);
          const isNew = added.has(key);
          const id = `def-${String(index)}`;
          const at = (property: string) => errorList(errors, `fields.${String(index)}.${property}`);
          const itemLabel = `field ${field.label || String(index + 1)}`;
          const mode = cardinalityMode(field.cardinality);
          return (
            <li key={key} className="field-editor__item">
              <fieldset className="card">
                <legend>{field.label || "New field"}</legend>
                <FieldErrors id={undefined} errors={errorList(errors, `fields.${String(index)}`)} />
                <div className="grid">
                  <Field id={`${id}-label`} label="Label" errors={at("label")} required>
                    {(control) => (
                      <TextInput
                        {...control}
                        value={field.label}
                        onValueChange={(label) => {
                          const followName = isNew && field.name === toMachineName(field.label);
                          update(index, followName ? { label, name: toMachineName(label) } : { label });
                        }}
                      />
                    )}
                  </Field>
                  <Field
                    id={`${id}-name`}
                    label="Machine name"
                    errors={at("name")}
                    required
                    description={isNew ? "Lowercase letters, digits and underscores." : "Cannot be changed."}
                  >
                    {(control) => (
                      <TextInput
                        {...control}
                        className="input--code"
                        pattern={MACHINE_NAME_PATTERN}
                        readOnly={!isNew}
                        value={field.name}
                        onValueChange={(name) => {
                          update(index, { name });
                        }}
                      />
                    )}
                  </Field>
                  <Field id={`${id}-type`} label="Type" errors={at("field_type")} required>
                    {(control) => (
                      <Select
                        {...control}
                        value={field.field_type}
                        options={typeOptions}
                        onValueChange={(fieldType) => {
                          update(index, { field_type: fieldType, settings: {} });
                        }}
                      />
                    )}
                  </Field>
                  <Field id={`${id}-cardinality`} label="Number of values" errors={at("cardinality")}>
                    {(control) => (
                      <Select
                        {...control}
                        value={mode}
                        options={CARDINALITY_OPTIONS}
                        onValueChange={(next) => {
                          update(index, { cardinality: next === "single" ? 1 : next === "unlimited" ? null : 2 });
                        }}
                      />
                    )}
                  </Field>
                  {mode === "limited" && (
                    <Field id={`${id}-limit`} label="Maximum number of values" required>
                      {(control) => (
                        <NumberInput
                          {...control}
                          integer
                          min={2}
                          value={field.cardinality}
                          onValueChange={(value) => {
                            update(index, { cardinality: value ?? 2 });
                          }}
                        />
                      )}
                    </Field>
                  )}
                </div>
                <Field id={`${id}-description`} label="Help text" errors={at("description")}>
                  {(control) => (
                    <TextInput
                      {...control}
                      value={field.description}
                      onValueChange={(description) => {
                        update(index, { description });
                      }}
                    />
                  )}
                </Field>
                <CheckboxField
                  id={`${id}-required`}
                  label="Required"
                  errors={at("required")}
                  checked={field.required}
                  onCheckedChange={(required) => {
                    update(index, { required });
                  }}
                />
                <CheckboxField
                  id={`${id}-per_language`}
                  label="Translated per language"
                  description="Each translation has its own value. Otherwise one value is shared by every language and changed on the original only."
                  errors={at("per_language")}
                  checked={field.per_language === true}
                  onCheckedChange={(per_language) => {
                    update(index, { per_language });
                  }}
                />
                <SettingsEditor
                  field={field}
                  id={id}
                  errors={at("settings")}
                  onChange={(settings) => {
                    update(index, { settings });
                  }}
                />
                <ReorderControls
                  index={index}
                  count={fields.length}
                  itemLabel={itemLabel}
                  onMove={(from, to) => {
                    list.move(from, to);
                    onChange(moveItem(fields, from, to));
                  }}
                  onRemove={() => {
                    list.remove(index);
                    onChange(removeItem(fields, index));
                  }}
                  confirmRemove={
                    isNew
                      ? undefined
                      : {
                          title: `Remove the ${field.label} field?`,
                          message: "When you save, its values are deleted from every item of this bundle.",
                        }
                  }
                />
              </fieldset>
            </li>
          );
        })}
      </ol>
      <Button
        onClick={() => {
          const key = list.add();
          setAdded(new Set([...added, key]));
          onChange([...fields, newField()]);
        }}
      >
        Add field
      </Button>
    </div>
  );
}
