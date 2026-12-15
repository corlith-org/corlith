import type { ReactNode } from "react";
import { cx } from "../lib/cx";

/** Props a form control receives from its {@link Field} wrapper. */
export interface ControlProps {
  id: string;
  "aria-describedby"?: string;
  "aria-invalid"?: true;
  required?: boolean;
}

interface Described {
  describedBy: string | undefined;
  descriptionId: string | undefined;
  errorId: string | undefined;
}

function describe(id: string, description: string | undefined, errors: readonly string[]): Described {
  const descriptionId = description ? `${id}-description` : undefined;
  const errorId = errors.length > 0 ? `${id}-error` : undefined;
  const ids = [descriptionId, errorId].filter(Boolean).join(" ");
  return { describedBy: ids === "" ? undefined : ids, descriptionId, errorId };
}

export function FieldErrors({ id, errors }: { id: string | undefined; errors: readonly string[] }) {
  if (errors.length === 0) {
    return null;
  }
  return (
    <div id={id} className="field__errors">
      {errors.map((message) => (
        <p key={message}>{message}</p>
      ))}
    </div>
  );
}

/**
 * Required fields get a visual asterisk from CSS (`.field__label--required::after`), not
 * markup: the label's text then equals the control's accessible name ("Password", not
 * "Password *"), which is what assistive technology announces, voice control users say and
 * label-based queries match. `required` itself is exposed on the control.
 */
function labelClass(required: boolean): string {
  return cx("field__label", required && "field__label--required");
}

export interface FieldProps {
  id: string;
  label: ReactNode;
  description?: string;
  errors?: readonly string[];
  required?: boolean;
  /** Renders the control, wired to the label, description and errors. */
  children: (control: ControlProps) => ReactNode;
}

/** A labelled form control with description and error text (linked via aria-describedby). */
export function Field({ id, label, description, errors = [], required = false, children }: FieldProps) {
  const { describedBy, descriptionId, errorId } = describe(id, description, errors);
  return (
    <div className={cx("field", errorId && "field--invalid")}>
      <label htmlFor={id} className={labelClass(required)}>
        {label}
      </label>
      {description && (
        <p id={descriptionId} className="field__description">
          {description}
        </p>
      )}
      {children({
        id,
        "aria-describedby": describedBy,
        "aria-invalid": errorId ? true : undefined,
        required,
      })}
      <FieldErrors id={errorId} errors={errors} />
    </div>
  );
}

export interface CheckboxFieldProps {
  id: string;
  label: ReactNode;
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  description?: string;
  errors?: readonly string[];
  disabled?: boolean;
}

/** A checkbox with its label beside it, plus description and errors. */
export function CheckboxField({
  id,
  label,
  checked,
  onCheckedChange,
  description,
  errors = [],
  disabled,
}: CheckboxFieldProps) {
  const { describedBy, descriptionId, errorId } = describe(id, description, errors);
  return (
    <div className={cx("field", "field--checkbox", errorId && "field--invalid")}>
      <div className="field__check">
        <input
          id={id}
          type="checkbox"
          checked={checked}
          disabled={disabled}
          aria-describedby={describedBy}
          aria-invalid={errorId ? true : undefined}
          onChange={(event) => {
            onCheckedChange(event.target.checked);
          }}
        />
        <label htmlFor={id} className="field__label">
          {label}
        </label>
      </div>
      {description && (
        <p id={descriptionId} className="field__description">
          {description}
        </p>
      )}
      <FieldErrors id={errorId} errors={errors} />
    </div>
  );
}

export interface FieldsetProps {
  id: string;
  legend: ReactNode;
  description?: string;
  errors?: readonly string[];
  required?: boolean;
  children: ReactNode;
  className?: string;
}

/** A group of controls (checkbox lists, multi-value fields) under one legend. */
export function Fieldset({ id, legend, description, errors = [], required = false, children, className }: FieldsetProps) {
  const { describedBy, descriptionId, errorId } = describe(id, description, errors);
  return (
    <fieldset
      id={id}
      className={cx("field", "fieldset", errorId && "field--invalid", className)}
      aria-describedby={describedBy}
    >
      <legend className={labelClass(required)}>{legend}</legend>
      {description && (
        <p id={descriptionId} className="field__description">
          {description}
        </p>
      )}
      {children}
      <FieldErrors id={errorId} errors={errors} />
    </fieldset>
  );
}
