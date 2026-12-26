import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../components/Button";
import { Notice } from "../../components/display";
import { PageHeader } from "../../components/PageHeader";
import { useAppForm } from "../../hooks/useAppForm";
import { useT } from "../../hooks/useMessages";
import { useTokenFreeAddress } from "../../hooks/useTokenFreeAddress";
import { ACCOUNT_ADDRESS_CONFIRM_URL, ACCOUNT_ADDRESS_URL, LOGIN_URL } from "../../lib/routes";
import type { ConfirmAddressPayload, ConfirmAddressProps } from "../../types/contract";

/**
 * The page the link that confirms an address leads to. As with {@link SignInLink}, the button uses
 * the link, not opening the page; and only in the session of the account that asked for it.
 */
export default function ConfirmAddress({ token, signed_in }: ConfirmAddressProps) {
  const t = useT();
  const form = useAppForm<ConfirmAddressPayload>({ token });
  useTokenFreeAddress(ACCOUNT_ADDRESS_CONFIRM_URL);
  const errors = form.error("token");
  const title = t("auth-address-link-title");
  if (token === "" || errors.includes(t("auth-link-invalid"))) {
    return (
      <>
        <PageHeader title={title} />
        <Notice level="error" title={t("auth-link-unusable-title")}>
          <p>
            {t("auth-link-unusable")} {t("auth-address-link-other-account")} <Link href={ACCOUNT_ADDRESS_URL}>{t("auth-link-new")}</Link>
          </p>
        </Notice>
      </>
    );
  }
  if (!signed_in) {
    return (
      <>
        <PageHeader title={title} />
        <Notice level="info" title={t("auth-address-sign-in-title")}>
          <p>
            {t("auth-address-sign-in")} <Link href={LOGIN_URL}>{t("auth-login-title")}</Link>
          </p>
        </Notice>
      </>
    );
  }
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", ACCOUNT_ADDRESS_CONFIRM_URL);
  };
  return (
    <>
      <PageHeader title={title} description={t("auth-address-link-description")} />
      <form className="form" onSubmit={onSubmit}>
        {errors.length > 0 && (
          <Notice level="warning" title={t("auth-link-not-now-title")}>
            <p>{t("auth-link-not-now", { reason: errors.join(" ") })}</p>
          </Notice>
        )}
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t("auth-address-link-submit")}
          </Button>
        </div>
      </form>
    </>
  );
}
