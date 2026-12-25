import { useEffect, useRef, useState, type InputHTMLAttributes, type Ref, type SelectHTMLAttributes, type TextareaHTMLAttributes } from "react";
import { useT, type Translate } from "../hooks/useMessages";
import { useZone } from "../hooks/useShared";
import { cx } from "../lib/cx";
import { fromLocalInput, toLocalInput } from "../lib/format";
import type { JsonValue } from "../types/json";

type InputBase = Omit<InputHTMLAttributes<HTMLInputElement>, "value" | "onChange" | "type" | "checked">;

export interface TextInputProps extends InputBase {
  value: string;
  onValueChange: (value: string) => void;
  type?: "text" | "email" | "url" | "password" | "search";
  ref?: Ref<HTMLInputElement>;
}

export function TextInput({ value, onValueChange, type = "text", className, ...rest }: TextInputProps) {
  return (
    <input
      type={type}
      className={cx("input", className)}
      value={value}
      onChange={(event) => {
        onValueChange(event.target.value);
      }}
      {...rest}
    />
  );
}

export interface TextAreaProps extends Omit<TextareaHTMLAttributes<HTMLTextAreaElement>, "value" | "onChange"> {
  value: string;
  onValueChange: (value: string) => void;
}

export function TextArea({ value, onValueChange, rows = 4, className, ...rest }: TextAreaProps) {
  return (
    <textarea
      className={cx("input", "input--textarea", className)}
      rows={rows}
      value={value}
      onChange={(event) => {
        onValueChange(event.target.value);
      }}
      {...rest}
    />
  );
}

export interface NumberInputProps extends Omit<InputBase, "step" | "inputMode"> {
  value: number | null;
  onValueChange: (value: number | null) => void;
  /** Whole numbers only. */
  integer?: boolean;
}

export function NumberInput({ value, onValueChange, integer = false, className, ...rest }: NumberInputProps) {
  return (
    <input
      type="number"
      className={cx("input", "input--number", className)}
      step={integer ? 1 : "any"}
      inputMode={integer ? "numeric" : "decimal"}
      value={value ?? ""}
      onChange={(event) => {
        const raw = event.target.value;
        onValueChange(raw === "" ? null : Number(raw));
      }}
      {...rest}
    />
  );
}

export interface CheckboxProps extends InputBase {
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
}

export function Checkbox({ checked, onCheckedChange, className, ...rest }: CheckboxProps) {
  return (
    <input
      type="checkbox"
      className={cx("checkbox", className)}
      checked={checked}
      onChange={(event) => {
        onCheckedChange(event.target.checked);
      }}
      {...rest}
    />
  );
}

export interface SelectOption {
  value: string;
  label: string;
}

export interface SelectProps extends Omit<SelectHTMLAttributes<HTMLSelectElement>, "value" | "onChange"> {
  value: string;
  onValueChange: (value: string) => void;
  options: readonly SelectOption[];
  /** Label of an empty first option ("" value); omit for none. */
  placeholder?: string;
}

export function Select({ value, onValueChange, options, placeholder, className, ...rest }: SelectProps) {
  return (
    <select
      className={cx("input", "input--select", className)}
      value={value}
      onChange={(event) => {
        onValueChange(event.target.value);
      }}
      {...rest}
    >
      {placeholder !== undefined && <option value="">{placeholder}</option>}
      {options.map((option) => (
        <option key={option.value} value={option.value}>
          {option.label}
        </option>
      ))}
    </select>
  );
}

export interface DateTimeInputProps extends InputBase {
  /** RFC 3339 timestamp, or "" for none. */
  value: string;
  /** Receives an RFC 3339 timestamp in UTC, or "" when cleared. */
  onValueChange: (value: string) => void;
}

/** A date-and-time picker on the site's clock, as times are shown, that reads and writes RFC 3339 timestamps. */
export function DateTimeInput({ value, onValueChange, className, ...rest }: DateTimeInputProps) {
  const zone = useZone();
  return (
    <input
      type="datetime-local"
      className={cx("input", className)}
      value={toLocalInput(value, zone)}
      onChange={(event) => {
        onValueChange(fromLocalInput(event.target.value, zone));
      }}
      {...rest}
    />
  );
}

export interface JsonInputProps extends Omit<TextAreaProps, "value" | "onValueChange" | "id"> {
  id: string;
  value: JsonValue;
  /** Called only with values that parse; an empty textarea is `null`. */
  onValueChange: (value: JsonValue) => void;
  /** Reject parsed values that are not JSON objects. */
  objectOnly?: boolean;
}

const stringify = (value: JsonValue): string => (value === null ? "" : JSON.stringify(value, null, 2));

function parseJson(text: string, objectOnly: boolean, t: Translate): { value: JsonValue } | { error: string } {
  if (text.trim() === "") {
    return { value: null };
  }
  try {
    const value = JSON.parse(text) as JsonValue;
    if (objectOnly && (typeof value !== "object" || value === null || Array.isArray(value))) {
      return { error: t("ui-json-object") };
    }
    return { value };
  } catch (error) {
    return { error: t("ui-json-invalid", { reason: (error as Error).message }) };
  }
}

/**
 * A JSON textarea. Invalid text is kept as typed, reported inline and through the native
 * constraint API (so the browser blocks submission), and never propagated as a value.
 */
export function JsonInput({ id, value, onValueChange, objectOnly = false, className, ...rest }: JsonInputProps) {
  const t = useT();
  const [text, setText] = useState(() => stringify(value));
  const [error, setError] = useState<string | null>(null);
  const ref = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    ref.current?.setCustomValidity(error ?? "");
  }, [error]);
  const errorId = `${id}-json-error`;
  const describedBy = [rest["aria-describedby"], error ? errorId : undefined].filter(Boolean).join(" ");
  return (
    <>
      <textarea
        {...rest}
        ref={ref}
        id={id}
        className={cx("input", "input--textarea", "input--code", className)}
        rows={rest.rows ?? 6}
        spellCheck={false}
        value={text}
        aria-describedby={describedBy === "" ? undefined : describedBy}
        aria-invalid={error ? true : rest["aria-invalid"]}
        onChange={(event) => {
          const next = event.target.value;
          setText(next);
          const parsed = parseJson(next, objectOnly, t);
          if ("error" in parsed) {
            setError(parsed.error);
          } else {
            setError(null);
            onValueChange(parsed.value);
          }
        }}
      />
      {error && (
        <p id={errorId} className="field__errors">
          {error}
        </p>
      )}
    </>
  );
}
