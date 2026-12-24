import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../components/Button";
import { Notice } from "../../components/display";
import { PageHeader } from "../../components/PageHeader";
import { useAppForm } from "../../hooks/useAppForm";
import { useT } from "../../hooks/useMessages";
import { useTokenFreeAddress } from "../../hooks/useTokenFreeAddress";
import { INVALID_TOKEN, LOGIN_URL, SIGN_IN_LINK_URL } from "../../lib/routes";
import type { SignInLinkPayload, TokenPageProps } from "../../types/contract";

/**
 * The page a one-time sign-in link leads to. The link is used up by the button, not by opening the
 * page: a program that looks at links before a person does must not use it up.
 */
export default function SignInLink({ token }: TokenPageProps) {
  const t = useT();
  const form = useAppForm<SignInLinkPayload>({ token });
  useTokenFreeAddress(SIGN_IN_LINK_URL);
  const errors = form.error("token");
  const unusable = token === "" || errors.includes(INVALID_TOKEN);
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", SIGN_IN_LINK_URL);
  };
  if (unusable) {
    return (
      <>
        <PageHeader title={t("auth-signin-link-title")} />
        <Notice level="error" title={t("auth-link-unusable-title")}>
          <p>
            {t("auth-link-unusable")} <Link href={LOGIN_URL}>{t("auth-signin-link-password")}</Link>
          </p>
        </Notice>
      </>
    );
  }
  return (
    <>
      <PageHeader title={t("auth-signin-link-title")} description={t("auth-signin-link-description")} />
      <form className="form" onSubmit={onSubmit}>
        {errors.length > 0 && (
          <Notice level="warning" title={t("auth-link-not-now-title")}>
            <p>{t("auth-link-not-now", { reason: errors.join(" ") })}</p>
          </Notice>
        )}
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t("auth-signin-link-submit")}
          </Button>
        </div>
      </form>
    </>
  );
}
