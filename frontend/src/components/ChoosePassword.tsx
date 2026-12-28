import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { useAppForm } from "../hooks/useAppForm";
import { useT } from "../hooks/useMessages";
import { useTokenFreeAddress } from "../hooks/useTokenFreeAddress";
import { FORGOT_PASSWORD_URL, REGISTER_URL, withTo } from "../lib/routes";
import type { TokenPayload } from "../types/contract";
import { Button } from "./Button";
import { Notice } from "./display";
import { CheckboxField, Field } from "./Field";
import { TextInput } from "./inputs";
import { PageHeader } from "./PageHeader";

/**
 * The page a mailed link leads to: choose a password (and, finishing a sign-up, the
 * username and whether update emails are wanted, which they are not unless the box is ticked).
 * The token from the link is read once to fill the form, removed from the address bar and sent
 * in the request body (never in a URL). Every unusable token shows the one message, with a way
 * to ask for a new link.
 */
export function ChoosePassword({
  title,
  action,
  path,
  token,
  to = null,
  submitLabel,
  newLink,
  signingUp = false,
}: {
  title: string;
  /** Ask for the username and about update emails too (finishing a sign-up). */
  signingUp?: boolean;
  action: string;
  /** The page's own path, which the address bar is reduced to. */
  path: string;
  token: string;
  /** The page of this site to go on to after sign-in. */
  to?: string | null;
  submitLabel: string;
  /** Where to ask for another link. */
  newLink: "register" | "forgot";
}) {
  const t = useT();
  const form = useAppForm<TokenPayload>(
    signingUp
      ? { token, username: "", password: "", password_confirmation: "", updates_opt_in: false, to }
      : { token, password: "", password_confirmation: "" },
  );
  useTokenFreeAddress(path);
  const tokenErrors = form.error("token");
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", action, {
      onError: () => {
        form.set("password", "");
        form.set("password_confirmation", "");
      },
    });
  };
  // A link that cannot be used at all, or one that can, but not right now (tried too often, or
  // being redeemed by another request): then the form stays, with the reason.
  const unusable = token === "" || tokenErrors.includes(t("auth-link-invalid"));
  const notNow = unusable ? [] : tokenErrors;
  return (
    <>
      <PageHeader title={title} />
      {unusable ? (
        <Notice level="error" title={t("auth-link-unusable-title")}>
          <p>
            {t("auth-link-unusable")}{" "}
            <Link href={newLink === "register" ? withTo(REGISTER_URL, to) : FORGOT_PASSWORD_URL}>{t("auth-link-new")}</Link>.
          </p>
        </Notice>
      ) : (
        <form className="form" onSubmit={onSubmit}>
          {notNow.length > 0 && (
            <Notice level="warning" title={t("auth-link-not-now-title")}>
              <p>{t("auth-link-not-now", { reason: notNow.join(" ") })}</p>
            </Notice>
          )}
          {signingUp && (
            <Field id="username" label={t("auth-username")} errors={form.error("username")} required>
              {(control) => (
                <TextInput
                  {...control}
                  autoComplete="username"
                  value={form.data.username ?? ""}
                  onValueChange={(value) => {
                    form.set("username", value);
                  }}
                />
              )}
            </Field>
          )}
          <Field id="password" label={t("auth-new-password")} errors={form.error("password")} required>
            {(control) => (
              <TextInput
                {...control}
                type="password"
                autoComplete="new-password"
                value={form.data.password}
                onValueChange={(value) => {
                  form.set("password", value);
                }}
              />
            )}
          </Field>
          <Field id="password_confirmation" label={t("auth-repeat-password")} errors={form.error("password_confirmation")} required>
            {(control) => (
              <TextInput
                {...control}
                type="password"
                autoComplete="new-password"
                value={form.data.password_confirmation}
                onValueChange={(value) => {
                  form.set("password_confirmation", value);
                }}
              />
            )}
          </Field>
          {signingUp && (
            <CheckboxField
              id="updates_opt_in"
              label={t("auth-updates")}
              checked={form.data.updates_opt_in ?? false}
              onCheckedChange={(checked) => {
                form.set("updates_opt_in", checked);
              }}
            />
          )}
          <div className="form__actions">
            <Button type="submit" variant="primary" disabled={form.processing}>
              {submitLabel}
            </Button>
          </div>
        </form>
      )}
    </>
  );
}
