import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../components/Button";
import { Field } from "../../components/Field";
import { TextInput } from "../../components/inputs";
import { PageHeader } from "../../components/PageHeader";
import { useAppForm } from "../../hooks/useAppForm";
import { useT } from "../../hooks/useMessages";
import { FORGOT_PASSWORD_URL, REGISTER_URL, withTo } from "../../lib/routes";
import type { LoginPayload, LoginProps } from "../../types/contract";

export default function Login({ accounts, to }: LoginProps) {
  const t = useT();
  const form = useAppForm<LoginPayload>({ identifier: "", password: "", to });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", "/login", {
      onError: () => {
        form.set("password", "");
      },
    });
  };
  return (
    <>
      <PageHeader title={t("auth-login-title")} />
      <form className="form" onSubmit={onSubmit}>
        <Field id="identifier" label={t("auth-login-identifier")} errors={form.error("identifier")} required>
          {(control) => (
            <TextInput
              {...control}
              autoComplete="username"
              value={form.data.identifier}
              onValueChange={(value) => {
                form.set("identifier", value);
              }}
            />
          )}
        </Field>
        <Field id="password" label={t("auth-password")} errors={form.error("password")} required>
          {(control) => (
            <TextInput
              {...control}
              type="password"
              autoComplete="current-password"
              value={form.data.password}
              onValueChange={(value) => {
                form.set("password", value);
              }}
            />
          )}
        </Field>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t("auth-login-title")}
          </Button>
        </div>
      </form>
      {(accounts.password_reset || accounts.registration) && (
        <p className="auth__links">
          {accounts.password_reset && <Link href={FORGOT_PASSWORD_URL}>{t("auth-forgot-title")}</Link>}
          {accounts.password_reset && accounts.registration && " "}
          {accounts.registration && <Link href={withTo(REGISTER_URL, to)}>{t("auth-create-account")}</Link>}
        </p>
      )}
    </>
  );
}
