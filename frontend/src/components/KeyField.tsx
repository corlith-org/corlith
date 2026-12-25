import { useT } from "../hooks/useMessages";
import type { ContentFormProps } from "../types/contract";
import { Field } from "./Field";
import { TextInput } from "./inputs";

export interface KeyFieldProps {
  state: NonNullable<ContentFormProps["item_key"]>;
  value: string;
  errors: readonly string[];
  onChange: (value: string) => void;
}

/**
 * The item's stable key: the one it has, which the form does not change, or a field for its first
 * one for whoever may give it. Nothing for an item without a key to anybody else.
 */
export function KeyField({ state, value, errors, onChange }: KeyFieldProps) {
  const t = useT();
  if (state.value !== null) {
    return (
      <Field id="key" label={t("admin-content-key")} description={t("admin-content-key-fixed")} errors={errors}>
        {(control) => <TextInput {...control} value={state.value ?? ""} readOnly onValueChange={() => undefined} />}
      </Field>
    );
  }
  if (!state.may_set) {
    return null;
  }
  return (
    <Field id="key" label={t("admin-content-key")} description={t("admin-content-key-help")} errors={errors}>
      {(control) => <TextInput {...control} value={value} autoComplete="off" autoCapitalize="none" spellCheck={false} onValueChange={onChange} />}
    </Field>
  );
}
