import { useState } from "react";
import { fallbackMessages } from "../lib/messages";
import { useT, type Translate } from "../hooks/useMessages";
import type { TermNode } from "../types/contract";
import type { JsonValue } from "../types/json";
import { Button } from "./Button";
import type { ControlProps } from "./Field";
import { Select, type SelectOption } from "./inputs";
import { ReferencePicker } from "./ReferencePicker";

/** `t` over the page-wide catalogue, for callers that have none of their own. */
const fallbackTranslate: Translate = (id, args) => fallbackMessages().format(id, args);

/** The terms of a tree as options, depth shown by a leading dash per level. */
export function termOptions(nodes: readonly TermNode[], depth = 0, t: Translate = fallbackTranslate): SelectOption[] {
  return nodes.flatMap((node) => {
    const label = `${"— ".repeat(depth)}${node.title}`;
    return [{ value: node.id, label: node.published ? label : t("admin-editor-term-unpublished", { label }) }, ...termOptions(node.children, depth + 1, t)];
  });
}

/** A typed new term: `{ "new": "<name>" }`. */
export function newTermName(value: JsonValue): string | null {
  if (typeof value === "object" && value !== null && !Array.isArray(value) && Object.keys(value).length === 1 && typeof value.new === "string") {
    return value.new;
  }
  return null;
}

export interface TermSelectProps {
  tree: readonly TermNode[];
  value: JsonValue;
  onChange: (value: JsonValue) => void;
  control: ControlProps & { "aria-label"?: string };
}

/** Pick one term from its set's tree (the terms the user may view). */
export function TermSelect({ tree, value, onChange, control }: TermSelectProps) {
  const t = useT();
  return (
    <Select
      {...control}
      value={typeof value === "string" ? value : ""}
      onValueChange={onChange}
      placeholder={t("admin-editor-none")}
      options={termOptions(tree, 0, t)}
    />
  );
}

export interface TermAutocompleteProps {
  set: string | null;
  value: JsonValue;
  onChange: (value: JsonValue) => void;
  control: ControlProps & { "aria-label"?: string };
  /** The user may add a term by typing its name (the server checks again). */
  canCreate: boolean;
}

/**
 * Find a term by name; with `canCreate`, or add a new one by typing its name (sent as
 * `{ "new": "<name>" }`; the server creates it, or uses an existing term of that name).
 */
export function TermAutocomplete({ set, value, onChange, control, canCreate }: TermAutocompleteProps) {
  const t = useT();
  const [name, setName] = useState("");
  const typed = newTermName(value);
  if (typed !== null) {
    return (
      <p className="reference-picker__current">
        {t("admin-editor-new-term")} <strong>{typed}</strong>{" "}
        <Button
          variant="secondary"
          onClick={() => {
            onChange("");
          }}
        >
          {t("common-remove")}
        </Button>
      </p>
    );
  }
  const newId = `${control.id}-new`;
  return (
    <div className="term-autocomplete">
      <ReferencePicker
        targetType="term"
        targetSubtypes={set === null ? [] : [set]}
        value={typeof value === "string" ? value : ""}
        onChange={onChange}
        control={control}
      />
      {canCreate && (
        <div className="term-autocomplete__new">
          <label htmlFor={newId} className="field__label">
            {t("admin-editor-add-new-term")}
          </label>
          <input
            id={newId}
            className="input"
            value={name}
            maxLength={255}
            onChange={(event) => {
              setName(event.target.value);
            }}
          />
          <Button
            variant="secondary"
            disabled={name.trim() === ""}
            onClick={() => {
              onChange({ new: name.trim() });
              setName("");
            }}
          >
            {t("admin-editor-add-term")}
          </Button>
        </div>
      )}
    </div>
  );
}
