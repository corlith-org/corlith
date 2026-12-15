import { useState, type ReactNode } from "react";
import { moveItem, removeItem, replaceItem } from "../lib/array";
import { toMachineName } from "../lib/format";
import type { DisplaySection } from "../types/contract";
import { Button } from "./Button";
import { Field, FieldErrors } from "./Field";
import { TextInput } from "./inputs";
import { ReorderControls } from "./ReorderControls";

export interface ArrangedListProps<T extends { field: string }> {
  /** The shown components, in order. */
  components: T[];
  /** Fields not shown. */
  hidden: string[];
  onChange: (components: T[], hidden: string[]) => void;
  /** A field's label. */
  labelOf: (field: string) => string;
  /** The component a hidden field gets when it is shown again. */
  revive: (field: string) => T;
  /** The controls of one row (the component's choices). */
  row: (component: T, update: (next: T) => void) => ReactNode;
  /** Fields that cannot be hidden (required in a form). */
  locked?: (field: string) => boolean;
  /** Errors of a component (`components.<field>…`). */
  errorsOf: (field: string) => string[];
  announce: (message: string) => void;
}

/**
 * The shown components of a presentation or entry form, in order, with keyboard-operable move
 * up / move down / hide buttons, and the hidden fields with a button to show each again.
 */
export function ArrangedList<T extends { field: string }>({ components, hidden, onChange, labelOf, revive, row, locked, errorsOf, announce }: ArrangedListProps<T>) {
  return (
    <>
      <ol className="value-list arranged-list">
        {components.map((component, index) => {
          const label = labelOf(component.field);
          const errors = errorsOf(component.field);
          const fixed = locked?.(component.field) ?? false;
          return (
            <li key={component.field} className="value-list__item">
              <fieldset className="fieldset arranged-list__row">
                <legend className="field__label">{label}</legend>
                {row(component, (next) => {
                  onChange(replaceItem(components, index, next), hidden);
                })}
                <FieldErrors id={errors.length > 0 ? `component-${component.field}-error` : undefined} errors={errors} />
              </fieldset>
              <ReorderControls
                index={index}
                count={components.length}
                itemLabel={label}
                onMove={(from, to) => {
                  onChange(moveItem(components, from, to), hidden);
                  announce(`${label} moved to position ${String(to + 1)} of ${String(components.length)}.`);
                }}
                onRemove={() => {
                  if (fixed) {
                    announce(`${label} is required and cannot be hidden.`);
                    return;
                  }
                  onChange(removeItem(components, index), [...hidden, component.field]);
                  announce(`${label} hidden.`);
                }}
              />
            </li>
          );
        })}
      </ol>
      {hidden.length > 0 && (
        <>
          <h3>Hidden</h3>
          <ul className="arranged-list__hidden">
            {hidden.map((field) => (
              <li key={field}>
                {labelOf(field)}{" "}
                <Button
                  variant="secondary"
                  aria-label={`Show ${labelOf(field)}`}
                  onClick={() => {
                    onChange(
                      [...components, revive(field)],
                      hidden.filter((name) => name !== field),
                    );
                    announce(`${labelOf(field)} shown, at the end.`);
                  }}
                >
                  Show
                </Button>
              </li>
            ))}
          </ul>
        </>
      )}
    </>
  );
}

export interface SectionsEditorProps {
  sections: DisplaySection[];
  onChange: (sections: DisplaySection[]) => void;
  errorsOf: (key: string) => string[];
}

/** The sections (labelled groups) a document's components can be put in. */
export function SectionsEditor({ sections, onChange, errorsOf }: SectionsEditorProps) {
  const [label, setLabel] = useState("");
  const name = toMachineName(label);
  return (
    <div className="sections-editor">
      {sections.length === 0 ? (
        <p className="empty-state">No sections: every field is shown on its own.</p>
      ) : (
        <ul className="value-list">
          {sections.map((section, index) => (
            <li key={section.name} className="value-list__item">
              <Field id={`section-${section.name}`} label={`Section ${section.name}`} errors={errorsOf(`sections.${section.name}.label`)}>
                {(control) => (
                  <TextInput
                    {...control}
                    value={section.label}
                    onValueChange={(value) => {
                      onChange(replaceItem(sections, index, { ...section, label: value }));
                    }}
                  />
                )}
              </Field>
              <Button
                variant="ghost"
                aria-label={`Remove section ${section.label}`}
                onClick={() => {
                  onChange(removeItem(sections, index));
                }}
              >
                Remove
              </Button>
            </li>
          ))}
        </ul>
      )}
      <Field id="new-section" label="New section">
        {(control) => <TextInput {...control} value={label} onValueChange={setLabel} />}
      </Field>
      <Button
        disabled={name === "" || sections.some((section) => section.name === name)}
        onClick={() => {
          onChange([...sections, { name, label: label.trim() }]);
          setLabel("");
        }}
      >
        Add section
      </Button>
    </div>
  );
}
