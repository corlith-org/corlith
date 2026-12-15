import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../components/Button";
import { Field } from "../../components/Field";
import { TextInput } from "../../components/inputs";
import { PageHeader } from "../../components/PageHeader";
import { useAppForm } from "../../hooks/useAppForm";
import { FORGOT_PASSWORD_URL, REGISTER_URL } from "../../lib/routes";
import type { LoginPayload, LoginProps } from "../../types/contract";

export default function Login({ accounts }: LoginProps) {
  const form = useAppForm<LoginPayload>({ identifier: "", password: "" });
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
      <PageHeader title="Log in" />
      <form className="form" onSubmit={onSubmit}>
        <Field id="identifier" label="Username or email" errors={form.error("identifier")} required>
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
        <Field id="password" label="Password" errors={form.error("password")} required>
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
            Log in
          </Button>
        </div>
      </form>
      {(accounts.password_reset || accounts.registration) && (
        <p className="auth__links">
          {accounts.password_reset && <Link href={FORGOT_PASSWORD_URL}>Forgot your password?</Link>}
          {accounts.password_reset && accounts.registration && " "}
          {accounts.registration && <Link href={REGISTER_URL}>Create an account</Link>}
        </p>
      )}
    </>
  );
}
