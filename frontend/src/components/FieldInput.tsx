import { useListKeys } from "../hooks/useListKeys";
import { useT, type Translate } from "../hooks/useMessages";
import { moveItem, removeItem, replaceItem } from "../lib/array";
import { errorList } from "../lib/errors";
import { canAddValue, emptyValue, isMultiple, numberSetting, stringListSetting, stringSetting } from "../lib/fields";
import type { CompositionRules, FieldDefinition, FileView, FormTerms, InputControl, OfferedComponent, TextFormatChoice, UploadRules, ValidationErrors } from "../types/contract";
import type { JsonValue } from "../types/json";
import { Button } from "./Button";
import { Composer } from "./Composer";
import { DesignedField, type DesignLink } from "./DesignedField";
import { CheckboxField, Field, FieldErrors, Fieldset, type ControlProps } from "./Field";
import { FileInput } from "./FileInput";
import { FormattedTextInput } from "./FormattedTextInput";
import { Checkbox, DateTimeInput, JsonInput, NumberInput, Select, TextArea, TextInput } from "./inputs";
import { ReferencePicker } from "./ReferencePicker";
import { ReorderControls } from "./ReorderControls";
import { TermAutocomplete, TermSelect } from "./TermInputs";

const UUID_PATTERN = "[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}";

/** What a form without upload rights (or without media props) is given. */
const NO_MEDIA: Readonly<Record<string, FileView>> = {};
const NO_UPLOAD: UploadRules = { allowed: false, max_bytes: 0, types: [], extensions: [], url: "" };

const asString = (value: JsonValue): string => (typeof value === "string" ? value : "");
const asNumber = (value: JsonValue): number | null => (typeof value === "number" ? value : null);

/** What an entry form chose for a field: its control, settings and placeholder. */
interface Choice {
  control: InputControl | null;
  settings: Record<string, unknown>;
  placeholder: string;
  terms: FormTerms[string] | undefined;
  /** For a composition: what the composer offers. */
  composition: CompositionRules | undefined;
  /** For a composition that can be designed: the way to the designer. */
  design: DesignLink | undefined;
}

const NO_CHOICE: Choice = { control: null, settings: {}, placeholder: "", terms: undefined, composition: undefined, design: undefined };

interface ValueInputProps {
  field: FieldDefinition;
  value: JsonValue;
  onChange: (value: JsonValue) => void;
  control: ControlProps & { "aria-label"?: string };
  textFormats: readonly TextFormatChoice[];
  media: Readonly<Record<string, FileView>>;
  upload: UploadRules;
  choice: Choice;
}

/** A positive whole-number setting, if present. */
function rowsSetting(settings: Record<string, unknown>): number | undefined {
  const rows = settings.rows;
  return typeof rows === "number" && Number.isInteger(rows) && rows > 0 ? rows : undefined;
}

/**
 * The control for one value of a field: the one the entry form chose, when it chose one this
 * frontend has, else by field type.
 */
function ValueInput(props: ValueInputProps) {
  const { field, value, onChange, control, choice } = props;
  const placeholder = choice.placeholder === "" ? undefined : choice.placeholder;
  switch (choice.control) {
    case "text_area":
      return <TextArea {...control} rows={rowsSetting(choice.settings) ?? 6} placeholder={placeholder} value={asString(value)} onValueChange={onChange} />;
    case "radios":
      // Grouped by the field's fieldset (one value) or named by the item's label (several).
      return (
        <div
          className="radio-list"
          id={control.id}
          role={control["aria-label"] === undefined ? undefined : "radiogroup"}
          aria-label={control["aria-label"]}
          aria-describedby={control["aria-describedby"]}
        >
          {stringListSetting(field, "allowed_values").map((allowed) => (
            <label key={allowed} className="radio-list__item">
              <input
                type="radio"
                name={control.id}
                value={allowed}
                checked={value === allowed}
                required={control.required}
                onChange={() => {
                  onChange(allowed);
                }}
              />{" "}
              {allowed}
            </label>
          ))}
        </div>
      );
    case "term_select":
      return <TermSelect tree={choice.terms?.tree ?? []} value={value} onChange={onChange} control={control} />;
    case "term_autocomplete":
      return (
        <TermAutocomplete
          set={choice.terms?.set ?? null}
          value={value}
          onChange={onChange}
          control={control}
          canCreate={choice.terms?.can_create ?? false}
        />
      );
    default:
      return <TypeInput {...props} placeholder={placeholder} />;
  }
}

/** The control for one value of a field, chosen by field type. */
function TypeInput({ field, value, onChange, control, textFormats, media, upload, placeholder, choice }: ValueInputProps & { placeholder: string | undefined }) {
  const t = useT();
  switch (field.field_type) {
    case "composition": {
      const composer = (
        <Composer
          id={control.id}
          label={control["aria-label"] ?? field.label}
          value={value}
          onChange={onChange}
          rules={choice.composition}
          media={media}
          upload={upload}
        />
      );
      return choice.composition?.design === true ? (
        <DesignedField id={control.id} label={control["aria-label"] ?? field.label} field={field.name} value={value} rules={choice.composition} link={choice.design}>
          {composer}
        </DesignedField>
      ) : (
        composer
      );
    }
    case "file":
    case "image":
      return <FileInput field={field} value={value} onChange={onChange} control={control} media={media} upload={upload} />;
    case "formatted_text":
      return <FormattedTextInput field={field} value={value} onChange={onChange} control={control} formats={textFormats} />;
    case "text":
    case "email":
    case "url":
      return (
        <TextInput
          {...control}
          type={field.field_type === "text" ? "text" : field.field_type}
          maxLength={numberSetting(field, "max_length")}
          placeholder={placeholder}
          value={asString(value)}
          onValueChange={onChange}
        />
      );
    case "long_text":
      return <TextArea {...control} rows={6} value={asString(value)} onValueChange={onChange} />;
    case "integer":
    case "decimal":
      return (
        <NumberInput
          {...control}
          integer={field.field_type === "integer"}
          min={numberSetting(field, "min")}
          max={numberSetting(field, "max")}
          placeholder={placeholder}
          value={asNumber(value)}
          onValueChange={onChange}
        />
      );
    case "boolean":
      return <Checkbox {...control} checked={value === true} onCheckedChange={onChange} />;
    case "datetime":
      return <DateTimeInput {...control} value={asString(value)} onValueChange={onChange} />;
    case "list":
      return (
        <Select
          {...control}
          value={asString(value)}
          onValueChange={onChange}
          placeholder={t("admin-editor-select")}
          options={stringListSetting(field, "allowed_values").map((allowed) => ({ value: allowed, label: allowed }))}
        />
      );
    case "entity_reference": {
      const target = stringSetting(field, "target_type");
      if (target !== undefined) {
        return (
          <ReferencePicker
            targetType={target}
            targetSubtypes={stringListSetting(field, "target_subtypes")}
            value={asString(value)}
            onChange={onChange}
            control={control}
          />
        );
      }
      // Without a target type there is nothing to search: the raw id.
      return (
        <TextInput
          {...control}
          className="input--code"
          pattern={UUID_PATTERN}
          spellCheck={false}
          autoComplete="off"
          placeholder="00000000-0000-0000-0000-000000000000"
          value={asString(value)}
          onValueChange={onChange}
        />
      );
    }
    default:
      // `json` and custom field types: edit the raw JSON value.
      return <JsonInput {...control} value={value} onValueChange={onChange} />;
  }
}

function referenceHint(field: FieldDefinition, t: Translate): string | undefined {
  const target = stringSetting(field, "target_type");
  if (field.field_type !== "entity_reference" || target === undefined) {
    return undefined;
  }
  return t("admin-editor-reference-hint", { type: target });
}

function describe(field: FieldDefinition, t: Translate): string | undefined {
  const parts = [field.description, referenceHint(field, t)].filter(Boolean);
  return parts.length > 0 ? parts.join(" ") : undefined;
}

export interface FieldInputProps {
  field: FieldDefinition;
  value: JsonValue;
  onChange: (value: JsonValue) => void;
  /** All validation errors of the form; this field's are keyed `fields.<name>[.<index>]`. */
  errors: ValidationErrors;
  /** The text formats formatted-text fields offer (`text_formats` of the form's props). */
  textFormats?: readonly TextFormatChoice[];
  /** The files the form's fields reference, by id (`media` of the form's props). */
  media?: Readonly<Record<string, FileView>>;
  /** The upload rules (`upload` of the form's props). */
  upload?: UploadRules;
  /** What the entry form offers for the field: its control, texts and requiredness. */
  offered?: OfferedComponent;
  /** For a term input: the term set and its terms (`terms[field]` of the form's props). */
  terms?: FormTerms[string];
  /** For a composition: what the composer offers (`composition[field]` of the form's props). */
  composition?: CompositionRules;
  /** For a composition that can be designed: the way to the designer (saved items only). */
  design?: DesignLink;
}

/**
 * The input(s) for one entity field, driven by its definition and, when given, by what the
 * entry form offers for it (its control and settings, label, help text, placeholder, and a
 * requiredness that can only be stricter than the definition's).
 */
export function FieldInput({ field: definition, value, onChange, errors, textFormats = [], media = NO_MEDIA, upload = NO_UPLOAD, offered, terms, composition, design }: FieldInputProps) {
  const t = useT();
  const field: FieldDefinition =
    offered === undefined
      ? definition
      : { ...definition, label: offered.label, description: offered.help, required: definition.required || offered.required };
  const choice: Choice =
    offered === undefined
      ? { ...NO_CHOICE, composition, design }
      : { control: offered.control, settings: offered.settings, placeholder: offered.placeholder, terms, composition, design };
  const id = `field-${field.name}`;
  const key = `fields.${field.name}`;
  const fieldErrors = errorList(errors, key);
  const description = describe(field, t);
  if (isMultiple(field)) {
    return (
      <MultiValueInput
        field={field}
        id={id}
        errorKey={key}
        items={Array.isArray(value) ? value : [value]}
        onChange={onChange}
        errors={errors}
        description={description}
        textFormats={textFormats}
        media={media}
        upload={upload}
        choice={choice}
      />
    );
  }
  if (choice.control === "radios") {
    return (
      <Fieldset id={`${id}-group`} legend={field.label} description={description} errors={fieldErrors} required={field.required}>
        <ValueInput
          field={field}
          value={value}
          onChange={onChange}
          control={{ id, required: field.required }}
          textFormats={textFormats}
          media={media}
          upload={upload}
          choice={choice}
        />
      </Fieldset>
    );
  }
  if (field.field_type === "boolean") {
    return (
      <CheckboxField
        id={id}
        label={field.label}
        description={description}
        errors={fieldErrors}
        checked={value === true}
        onCheckedChange={onChange}
      />
    );
  }
  return (
    <Field id={id} label={field.label} description={description} errors={fieldErrors} required={field.required}>
      {(control) => (
        <ValueInput
          field={field}
          value={value}
          onChange={onChange}
          control={control}
          textFormats={textFormats}
          media={media}
          upload={upload}
          choice={choice}
        />
      )}
    </Field>
  );
}

interface MultiValueInputProps {
  field: FieldDefinition;
  id: string;
  errorKey: string;
  items: JsonValue[];
  onChange: (value: JsonValue[]) => void;
  errors: ValidationErrors;
  description: string | undefined;
  textFormats: readonly TextFormatChoice[];
  media: Readonly<Record<string, FileView>>;
  upload: UploadRules;
  choice: Choice;
}

function MultiValueInput({ field, id, errorKey, items, onChange, errors, description, textFormats, media, upload, choice }: MultiValueInputProps) {
  const t = useT();
  const list = useListKeys(items.length);
  const accepts = field.cardinality === null ? t("admin-editor-accepts-any") : t("admin-editor-accepts-up-to", { max: field.cardinality });
  return (
    <Fieldset
      id={id}
      legend={field.label}
      required={field.required}
      errors={errorList(errors, errorKey)}
      description={[description, accepts].filter(Boolean).join(" ")}
    >
      <ol className="value-list">
        {items.map((item, index) => {
          const itemLabel = t("admin-editor-item-label", { label: field.label, n: index + 1 });
          const itemId = `${id}-${String(index)}`;
          const itemErrors = errorList(errors, `${errorKey}.${String(index)}`);
          const errorId = itemErrors.length > 0 ? `${itemId}-error` : undefined;
          return (
            <li key={list.keys[index]} className="value-list__item">
              <div className="value-list__control">
                <ValueInput
                  field={field}
                  value={item}
                  onChange={(next) => {
                    onChange(replaceItem(items, index, next));
                  }}
                  control={{
                    id: itemId,
                    "aria-label": itemLabel,
                    "aria-describedby": errorId,
                    "aria-invalid": errorId ? true : undefined,
                    required: field.required && index === 0,
                  }}
                  textFormats={textFormats}
                  media={media}
                  upload={upload}
                  choice={choice}
                />
                <FieldErrors id={errorId} errors={itemErrors} />
              </div>
              <ReorderControls
                index={index}
                count={items.length}
                itemLabel={itemLabel}
                onMove={(from, to) => {
                  list.move(from, to);
                  onChange(moveItem(items, from, to));
                }}
                onRemove={() => {
                  list.remove(index);
                  onChange(removeItem(items, index));
                }}
              />
            </li>
          );
        })}
      </ol>
      <Button
        disabled={!canAddValue(field, items.length)}
        onClick={() => {
          list.add();
          onChange([...items, emptyValue(field)]);
        }}
      >
        {t("admin-editor-add-another", { label: field.label })}
      </Button>
    </Fieldset>
  );
}
