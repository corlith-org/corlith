import type { SubmitEvent } from "react";
import { Button } from "../../components/Button";
import { Field } from "../../components/Field";
import { TextInput } from "../../components/inputs";
import { PageHeader } from "../../components/PageHeader";
import { useAppForm } from "../../hooks/useAppForm";
import { useT } from "../../hooks/useMessages";
import type { PassProps } from "../../types/contract";

/** The password of a part of the site a plugin closed: checked by the host, never shown to the plugin. */
export default function Pass({ action, to }: PassProps) {
  const t = useT();
  const form = useAppForm({ password: "", to });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", action, {
      onFinish: () => {
        form.set("password", "");
      },
    });
  };
  return (
    <>
      <PageHeader title={t("auth-pass-title")} description={t("auth-pass-description")} />
      <form className="form" onSubmit={onSubmit}>
        <Field id="password" label={t("auth-pass-password")} errors={form.error("password")} required>
          {(control) => (
            <TextInput
              {...control}
              type="password"
              autoComplete="off"
              value={form.data.password}
              onValueChange={(value) => {
                form.set("password", value);
              }}
            />
          )}
        </Field>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t("auth-pass-continue")}
          </Button>
        </div>
      </form>
    </>
  );
}
