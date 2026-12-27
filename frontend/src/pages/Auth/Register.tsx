import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../components/Button";
import { CheckboxField, Field } from "../../components/Field";
import { TextInput } from "../../components/inputs";
import { PageHeader } from "../../components/PageHeader";
import { useAppForm } from "../../hooks/useAppForm";
import { useT } from "../../hooks/useMessages";
import { LOGIN_URL, REGISTER_URL, withTo } from "../../lib/routes";
import type { RegisterPayload } from "../../types/contract";

/**
 * Sign up: the address, and an optional choice to receive product and security update
 * emails (off unless the visitor ticks it). The username and password are chosen later,
 * on the page the mailed link leads to, so nothing here depends on accounts that already
 * exist.
 */
export default function Register({ to = null }: { to?: string | null }) {
  const t = useT();
  const form = useAppForm<RegisterPayload>({ email: "", updates_opt_in: false, to });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", REGISTER_URL);
  };
  return (
    <>
      <PageHeader
        title={t("auth-create-account")}
        description={t("auth-register-description")}
      />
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
        <CheckboxField
          id="updates_opt_in"
          label={t("auth-register-updates")}
          checked={form.data.updates_opt_in}
          onCheckedChange={(checked) => {
            form.set("updates_opt_in", checked);
          }}
        />
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t("auth-send-link")}
          </Button>
        </div>
      </form>
      <p className="auth__links">
        <Link href={withTo(LOGIN_URL, to)}>{t("auth-back-to-login")}</Link>
      </p>
    </>
  );
}
