import { useT } from "../hooks/useMessages";
import { Field } from "./Field";
import { TextInput } from "./inputs";

export interface SecondStepFieldProps {
  id: string;
  value: string;
  onValueChange: (value: string) => void;
  errors: string[];
}

/**
 * The second factor of a step-up: a current code of the account's authenticator, or one of its
 * recovery codes. Asked for, with the password, before any change of a credential while the
 * account has an authenticator.
 */
export function SecondStepField({ id, value, onValueChange, errors }: SecondStepFieldProps) {
  const t = useT();
  return (
    <Field id={id} label={t("admin-shell-second-step-label")} description={t("admin-shell-second-step-description")} errors={errors} required>
      {(control) => (
        <TextInput {...control} autoComplete="one-time-code" inputMode="text" autoCapitalize="characters" spellCheck={false} value={value} onValueChange={onValueChange} />
      )}
    </Field>
  );
}
