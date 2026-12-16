import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../components/Button";
import { Field } from "../../components/Field";
import { TextInput } from "../../components/inputs";
import { PageHeader } from "../../components/PageHeader";
import { useAppForm } from "../../hooks/useAppForm";
import { useT } from "../../hooks/useMessages";
import { FORGOT_PASSWORD_URL, LOGIN_URL } from "../../lib/routes";
import type { ForgotPasswordPayload } from "../../types/contract";

/** Ask for a password-reset link. The answer is the same whether or not the address has an account. */
export default function ForgotPassword() {
  const t = useT();
  const form = useAppForm<ForgotPasswordPayload>({ email: "" });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", FORGOT_PASSWORD_URL);
  };
  return (
    <>
      <PageHeader title={t("auth-forgot-title")} description={t("auth-forgot-description")} />
      <form className="form" onSubmit={onSubmit}>
        <Field id="email" label={t("auth-email")} errors={form.error("email")} required>
          {(control) => (
            <TextInput
              {...control}
              type="email"
              autoComplete="email"
              value={form.data.email}
              onValueChange={(value) => {
                form.set("email", value);
              }}
            />
          )}
        </Field>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t("auth-send-link")}
          </Button>
        </div>
      </form>
      <p className="auth__links">
        <Link href={LOGIN_URL}>{t("auth-back-to-login")}</Link>
      </p>
    </>
  );
}
