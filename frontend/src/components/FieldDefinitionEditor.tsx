import { useState } from "react";
import { useListKeys } from "../hooks/useListKeys";
import { useT } from "../hooks/useMessages";
import { useCan } from "../hooks/useShared";
import { moveItem, removeItem, replaceItem } from "../lib/array";
import { errorList } from "../lib/errors";
import { newField, ON_DELETE_OPTIONS, settingsKind, type EditableField } from "../lib/field-settings";
import { KEY_PATTERN, toKey } from "../lib/format";
import { messageId } from "../lib/messages";
import { peopleUrl } from "../lib/routes";
import type { FieldTypeOption, ValidationErrors } from "../types/contract";
import type { JsonValue } from "../types/json";
import { Button } from "./Button";
import { CheckboxField, Field, FieldErrors } from "./Field";
import { JsonInput, NumberInput, Select, TextArea, TextInput } from "./inputs";
import { ReorderControls } from "./ReorderControls";

type CardinalityMode = "single" | "limited" | "unlimited";

const CARDINALITY_OPTIONS = [
  { value: "single", label: messageId("admin-structure-cardinality-single") },
  { value: "limited", label: messageId("admin-structure-cardinality-limited") },
  { value: "unlimited", label: messageId("admin-structure-cardinality-unlimited") },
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
  const t = useT();
  const can = useCan();
  const s = field.settings;
  const set = (key: string, value: JsonValue) => {
    onChange({ ...s, [key]: value });
  };
  const kind = settingsKind(field.field_type);
  if (kind === "none") {
    return <FieldErrors id={undefined} errors={errors} />;
  }
  if (field.field_type === "composition") {
    const { design, ...rest } = s;
    return (
      <div className="settings">
        <CheckboxField
          id={`${id}-design`}
          label={t("admin-structure-design")}
          description={t("admin-structure-design-help")}
          checked={design === true}
          onCheckedChange={(checked) => {
            onChange(checked ? { ...rest, design: true } : rest);
          }}
        />
        {design === true && can("role.administer") && (
          // A tab of its own: what is changed in this form is not saved yet.
          <p className="field__description">
            <a href={`${peopleUrl("permissions")}#permission-design.use`} target="_blank" rel="noopener">
              {t("admin-structure-design-who")}
            </a>
          </p>
        )}
        <Field id={`${id}-settings`} label={t("admin-structure-settings-json")} errors={errors}>
          {(control) => (
            <JsonInput
              {...control}
              objectOnly
              rows={4}
              value={rest}
              onValueChange={(value) => {
                const typed = typeof value === "object" && value !== null && !Array.isArray(value) ? value : {};
                onChange({ ...typed, ...(design === true ? { design: true } : {}) });
              }}
            />
          )}
        </Field>
      </div>
    );
  }
  if (kind === "json") {
    return (
      <Field id={`${id}-settings`} label={t("admin-structure-settings-json")} errors={errors}>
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
      body = numberField("max_length", t("admin-structure-max-length"), true);
      break;
    case "integer":
    case "decimal":
      body = (
        <>
          {numberField("min", t("admin-structure-minimum"), field.field_type === "integer")}
          {numberField("max", t("admin-structure-maximum"), field.field_type === "integer")}
        </>
      );
      break;
    case "list":
      body = (
        <Field id={`${id}-allowed_values`} label={t("admin-structure-allowed-values")} description={t("admin-structure-allowed-values-help")} required>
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
            label={t("admin-structure-allowed-types")}
            description={t("admin-structure-allowed-types-help")}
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
          {numberField("max_size", t("admin-structure-max-size"), true)}
          {field.field_type === "image" && (
            <>
              {numberField("max_width", t("admin-structure-max-width"), true)}
              {numberField("max_height", t("admin-structure-max-height"), true)}
              <CheckboxField
                id={`${id}-alt_required`}
                label={t("admin-structure-alt-required")}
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
          <Field id={`${id}-target_type`} label={t("admin-structure-target-type")} required>
            {(control) => (
              <TextInput
                {...control}
                pattern={KEY_PATTERN}
                value={str(s.target_type)}
                onValueChange={(value) => {
                  set("target_type", value);
                }}
              />
            )}
          </Field>
          <Field id={`${id}-target_subtypes`} label={t("admin-structure-target-subtypes")} description={t("admin-structure-target-subtypes-help")}>
            {(control) => (
              <TextInput
                {...control}
                value={strings(s.target_subtypes).join(",")}
                onValueChange={(value) => {
                  set("target_subtypes", value.split(","));
                }}
              />
            )}
          </Field>
          <Field
            id={`${id}-on_delete`}
            label={t("admin-structure-on-delete")}
            description={t("admin-structure-on-delete-help")}
          >
            {(control) => (
              <Select
                {...control}
                value={str(s.on_delete) || "restrict"}
                options={ON_DELETE_OPTIONS.map((option) => ({ value: option.value, label: t(option.label) }))}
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

/** Inline editor for a subtype's ordered field definitions. */
export function FieldDefinitionEditor({ fields, onChange, fieldTypes, errors }: FieldDefinitionEditorProps) {
  const t = useT();
  const list = useListKeys(fields.length);
  // Fields added in this session: their key is editable (existing names are fixed,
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
      {fields.length === 0 && <p className="empty-state">{t("admin-structure-no-fields")}</p>}
      <ol className="field-editor__list">
        {fields.map((field, index) => {
          const key = list.keys[index] ?? String(index);
          const isNew = added.has(key);
          const id = `def-${String(index)}`;
          const at = (property: string) => errorList(errors, `fields.${String(index)}.${property}`);
          const itemLabel = t("admin-structure-field-item", { name: field.label || String(index + 1) });
          const mode = cardinalityMode(field.cardinality);
          return (
            <li key={key} className="field-editor__item">
              <fieldset className="card">
                <legend>{field.label || t("admin-structure-new-field")}</legend>
                <FieldErrors id={undefined} errors={errorList(errors, `fields.${String(index)}`)} />
                <div className="grid">
                  <Field id={`${id}-label`} label={t("admin-structure-label")} errors={at("label")} required>
                    {(control) => (
                      <TextInput
                        {...control}
                        value={field.label}
                        onValueChange={(label) => {
                          const followName = isNew && field.name === toKey(field.label);
                          update(index, followName ? { label, name: toKey(label) } : { label });
                        }}
                      />
                    )}
                  </Field>
                  <Field
                    id={`${id}-name`}
                    label={t("admin-structure-key")}
                    errors={at("name")}
                    required
                    description={isNew ? t("admin-structure-key-new") : t("admin-structure-key-fixed")}
                  >
                    {(control) => (
                      <TextInput
                        {...control}
                        className="input--code"
                        pattern={KEY_PATTERN}
                        readOnly={!isNew}
                        value={field.name}
                        onValueChange={(name) => {
                          update(index, { name });
                        }}
                      />
                    )}
                  </Field>
                  <Field id={`${id}-type`} label={t("common-type")} errors={at("field_type")} required>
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
                  <Field id={`${id}-cardinality`} label={t("admin-structure-cardinality")} errors={at("cardinality")}>
                    {(control) => (
                      <Select
                        {...control}
                        value={mode}
                        options={CARDINALITY_OPTIONS.map((option) => ({ value: option.value, label: t(option.label) }))}
                        onValueChange={(next) => {
                          update(index, { cardinality: next === "single" ? 1 : next === "unlimited" ? null : 2 });
                        }}
                      />
                    )}
                  </Field>
                  {mode === "limited" && (
                    <Field id={`${id}-limit`} label={t("admin-structure-cardinality-limit")} required>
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
                <Field id={`${id}-description`} label={t("admin-structure-help-text")} errors={at("description")}>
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
                  label={t("common-required")}
                  errors={at("required")}
                  checked={field.required}
                  onCheckedChange={(required) => {
                    update(index, { required });
                  }}
                />
                <CheckboxField
                  id={`${id}-per_language`}
                  label={t("admin-structure-per-language")}
                  description={t("admin-structure-per-language-help")}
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
                          title: t("admin-structure-remove-title", { label: field.label }),
                          message: t("admin-structure-remove-message"),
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
        {t("admin-structure-add-field")}
      </Button>
    </div>
  );
}
