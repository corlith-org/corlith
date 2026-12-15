import { useState } from "react";
import { stringListSetting } from "../lib/fields";
import { TEXT_PREVIEW_URL } from "../lib/routes";
import { StreamError, postJson } from "../lib/stream";
import type { FieldDefinition, FormattedTextValue, SafeHtml, TextFormatChoice } from "../types/contract";
import type { JsonValue } from "../types/json";
import { Button } from "./Button";
import type { ControlProps } from "./Field";
import { FormattedText, isSafeHtml } from "./FormattedText";
import { Select, TextArea } from "./inputs";

/** `value` as a stored formatted-text value, if it is one. */
export function asFormatted(value: unknown): FormattedTextValue | null {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return null;
  }
  const { value: text, format } = value as Record<string, unknown>;
  return typeof text === "string" && typeof format === "string" ? { value: text, format } : null;
}

/** The formats a field offers: its `allowed_formats` (all when none are listed). */
export function offeredFormats(field: FieldDefinition, formats: readonly TextFormatChoice[]): TextFormatChoice[] {
  const allowed = stringListSetting(field, "allowed_formats");
  return formats.filter((format) => allowed.length === 0 || allowed.includes(format.name));
}

type Preview = { state: "idle" } | { state: "loading" } | { state: "shown"; html: SafeHtml } | { state: "failed"; message: string };

function failure(error: unknown): string {
  if (error instanceof StreamError) {
    const field = error.fields.value?.[0] ?? error.fields.format?.[0];
    return field ?? error.message;
  }
  return "The preview could not be loaded.";
}

export interface FormattedTextInputProps {
  field: FieldDefinition;
  value: JsonValue;
  onChange: (value: JsonValue) => void;
  control: ControlProps & { "aria-label"?: string };
  /** Every text format, each marked with whether the user may write in it. */
  formats: readonly TextFormatChoice[];
}

/**
 * A formatted-text value: a plain textarea for the source, a picker of the formats the user
 * may write in (a stored value's format is kept and shown even when it is not one of them),
 * and a preview the server renders and sanitises with the same rules as saving.
 */
export function FormattedTextInput({ field, value, onChange, control, formats }: FormattedTextInputProps) {
  const offered = offeredFormats(field, formats);
  const current = asFormatted(value);
  const format = current?.format ?? offered.find((choice) => choice.permitted)?.name ?? "";
  const text = current?.value ?? "";
  const [preview, setPreview] = useState<Preview>({ state: "idle" });
  const options = offered
    .filter((choice) => choice.permitted || choice.name === format)
    .map((choice) => ({
      value: choice.name,
      label: choice.permitted ? choice.label : `${choice.label} (you may not write in it)`,
    }));
  const change = (next: FormattedTextValue) => {
    onChange({ value: next.value, format: next.format });
    if (preview.state !== "idle") {
      setPreview({ state: "idle" });
    }
  };
  const showPreview = async () => {
    setPreview({ state: "loading" });
    try {
      const answer = (await postJson(TEXT_PREVIEW_URL, { format, value: text })) as { html?: unknown } | null;
      const html = answer?.html;
      setPreview(isSafeHtml(html) ? { state: "shown", html } : { state: "failed", message: "The preview could not be loaded." });
    } catch (error) {
      setPreview({ state: "failed", message: failure(error) });
    }
  };
  const formatId = `${control.id}-format`;
  return (
    <div className="formatted-input">
      <TextArea
        {...control}
        rows={10}
        value={text}
        onValueChange={(next) => {
          change({ value: next, format });
        }}
      />
      <div className="formatted-input__bar">
        <label htmlFor={formatId}>Text format</label>
        <Select
          id={formatId}
          value={format}
          options={options}
          onValueChange={(next) => {
            change({ value: text, format: next });
          }}
        />
        <Button
          disabled={preview.state === "loading" || format === ""}
          onClick={() => {
            void showPreview();
          }}
        >
          Preview
        </Button>
      </div>
      {preview.state === "failed" && (
        <p className="field__error" role="alert">
          {preview.message}
        </p>
      )}
      {preview.state === "shown" && (
        <section className="formatted-input__preview" aria-label={`Preview of ${field.label}`}>
          <FormattedText html={preview.html} />
        </section>
      )}
    </div>
  );
}
