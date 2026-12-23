import { useState } from "react";
import { useT } from "../hooks/useMessages";
import { CLASSIC, LOOK_PARTS, MODERN, lookCode, readLook, type LookPart } from "../lib/formLook";
import { messageId } from "../lib/messages";
import { Button } from "./Button";
import { Field, Fieldset } from "./Field";
import { Select, TextInput } from "./inputs";

const NAMES: Readonly<Record<LookPart, { label: string; choices: Readonly<Record<string, string>> }>> = {
  colours: {
    label: messageId("admin-look-colours"),
    choices: { page: messageId("admin-look-colours-page"), surface: messageId("admin-look-colours-surface"), accent: messageId("admin-look-colours-accent"), reversed: messageId("admin-look-colours-reversed") },
  },
  boxes: {
    label: messageId("admin-look-boxes"),
    choices: { outlined: messageId("admin-look-boxes-outlined"), filled: messageId("admin-look-boxes-filled"), underlined: messageId("admin-look-boxes-underlined") },
  },
  corners: {
    label: messageId("admin-look-corners"),
    choices: { theme: messageId("admin-look-corners-theme"), square: messageId("admin-look-corners-square"), rounded: messageId("admin-look-corners-rounded"), round: messageId("admin-look-corners-round") },
  },
  spacing: {
    label: messageId("admin-look-spacing"),
    choices: { normal: messageId("admin-look-spacing-normal"), tight: messageId("admin-look-spacing-tight"), loose: messageId("admin-look-spacing-loose") },
  },
  labels: { label: messageId("admin-look-labels"), choices: { above: messageId("admin-look-labels-above"), beside: messageId("admin-look-labels-beside") } },
  controls: {
    label: messageId("admin-look-controls"),
    choices: { medium: messageId("admin-look-controls-medium"), small: messageId("admin-look-controls-small"), large: messageId("admin-look-controls-large") },
  },
  button: { label: messageId("admin-look-button"), choices: { filled: messageId("admin-look-button-filled"), outlined: messageId("admin-look-button-outlined") } },
  button_place: {
    label: messageId("admin-look-button-place"),
    choices: { start: messageId("admin-look-button-place-start"), centre: messageId("admin-look-button-place-centre"), end: messageId("admin-look-button-place-end"), whole: messageId("admin-look-button-place-whole") },
  },
  frame: { label: messageId("admin-look-frame"), choices: { none: messageId("admin-look-frame-none"), line: messageId("admin-look-frame-line") } },
};

export interface LookFieldProps {
  id: string;
  label: string;
  description?: string;
  errors?: readonly string[];
  /** The look as text; empty: as the theme has it. */
  value: string;
  onChange: (value: string) => void;
}

/** A setting of the type `look`: how one form is drawn. As text it is copied to another. */
export function LookField({ id, label, description, errors, value, onChange }: LookFieldProps) {
  const t = useT();
  const [typed, setTyped] = useState<string | null>(null);
  const look = readLook(value) ?? {};
  const wrong = typed !== null && readLook(typed) === null;
  const set = (code: string) => {
    setTyped(null);
    onChange(code);
  };
  return (
    <Fieldset id={id} legend={label} description={description} errors={errors}>
      <div className="form__actions">
        <Button onClick={() => { set(MODERN); }}>{t("admin-look-modern")}</Button>
        <Button onClick={() => { set(CLASSIC); }}>{t("admin-look-classic")}</Button>
        <Button disabled={value === "" && typed === null} onClick={() => { set(""); }}>{t("admin-look-reset")}</Button>
      </div>
      <div className="look-field">
        {(Object.keys(LOOK_PARTS) as LookPart[]).map((part) => (
          <Field key={part} id={`${id}-${part}`} label={t(NAMES[part].label)}>
            {(control) => (
              <Select
                {...control}
                value={look[part] ?? LOOK_PARTS[part][0]}
                options={LOOK_PARTS[part].map((choice) => ({ value: choice, label: t(NAMES[part].choices[choice] ?? choice) }))}
                onValueChange={(choice) => { set(lookCode({ ...look, [part]: choice })); }}
              />
            )}
          </Field>
        ))}
      </div>
      <Field id={`${id}-text`} label={t("admin-look-text")} description={t("admin-look-text-help")} errors={wrong ? [t("admin-look-text-wrong")] : []}>
        {(control) => (
          <TextInput
            {...control}
            value={typed ?? value}
            onValueChange={(next) => {
              const read = readLook(next);
              setTyped(next);
              if (read !== null) {
                onChange(lookCode(read));
              }
            }}
          />
        )}
      </Field>
    </Fieldset>
  );
}
