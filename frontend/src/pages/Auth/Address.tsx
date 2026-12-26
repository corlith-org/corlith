import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../components/Button";
import { Badge, Notice, Time } from "../../components/display";
import { Field } from "../../components/Field";
import { TextInput } from "../../components/inputs";
import { PageHeader } from "../../components/PageHeader";
import { useAppForm } from "../../hooks/useAppForm";
import { useT } from "../../hooks/useMessages";
import { ACCOUNT_ADDRESS_LINK_URL, ACCOUNT_ADDRESS_URL, ACCOUNT_URL } from "../../lib/routes";
import type { AddressPageProps, AddressPayload } from "../../types/contract";

/** Send the link to the address the account has again. */
function ConfirmForm({ email }: { email: string }) {
  const t = useT();
  const form = useAppForm<Record<string, never>>({});
  const errors = form.error("address");
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", ACCOUNT_ADDRESS_LINK_URL);
  };
  return (
    <form className="form" aria-label={t("auth-address-confirm-heading")} onSubmit={onSubmit}>
      <h2>{t("auth-address-confirm-heading")}</h2>
      <p className="account-address">{t("auth-address-confirm-description", { address: email })}</p>
      {errors.length > 0 && (
        <Notice level="error">
          <p>{errors.join(" ")}</p>
        </Notice>
      )}
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={form.processing}>
          {t("auth-address-confirm-submit")}
        </Button>
      </div>
    </form>
  );
}

/**
 * The signed-in account's address: confirming it, and changing it by a link sent to the new one.
 * The answer and what waits are the same whether or not another account has the new address.
 */
export default function Address({ email, confirmed, waiting, second_step }: AddressPageProps) {
  const t = useT();
  const form = useAppForm<Required<AddressPayload>>({ email: "", password: "", otp: "" });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", ACCOUNT_ADDRESS_URL, {
      preserveState: "errors",
      onFinish: () => {
        form.set("password", "");
        form.set("otp", "");
      },
    });
  };
  return (
    <>
      <PageHeader title={t("auth-address-title")} />
      <p className="account-address">
        <bdi>{email}</bdi>{" "}
        <Badge tone={confirmed ? "success" : "warning"}>{confirmed ? t("auth-address-confirmed") : t("auth-address-unconfirmed")}</Badge>
      </p>
      {waiting !== null && (
        <Notice level="info" title={t("auth-address-waiting-title")}>
          <p className="account-address">
            {t("auth-address-waiting", { address: waiting.address })} {t("auth-address-waiting-until")} <Time value={waiting.expires_at} />
          </p>
        </Notice>
      )}
      {!confirmed && <ConfirmForm email={email} />}
      <form className="form" aria-label={t("auth-address-change-heading")} onSubmit={onSubmit}>
        <h2>{t("auth-address-change-heading")}</h2>
        <p>{t("auth-address-change-description")}</p>
        <Field id="email" label={t("auth-address-new")} errors={form.error("email")} required>
          {(control) => (
            <TextInput
              {...control}
              type="email"
              autoComplete="email"
              autoCapitalize="none"
              spellCheck={false}
              maxLength={254}
              value={form.data.email}
              onValueChange={(value) => {
                form.set("email", value);
              }}
            />
          )}
        </Field>
        <Field id="password" label={t("auth-enrol-password")} description={t("auth-address-password-description")} errors={form.error("password")} required>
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
        {second_step && (
          <Field id="otp" label={t("auth-code")} description={t("auth-twostep-code-description")} errors={form.error("otp")} required>
            {(control) => (
              <TextInput
                {...control}
                autoComplete="one-time-code"
                autoCapitalize="characters"
                spellCheck={false}
                value={form.data.otp}
                onValueChange={(value) => {
                  form.set("otp", value);
                }}
              />
            )}
          </Field>
        )}
        <div className="form__actions">
          <Button type="submit" variant={confirmed ? "primary" : "secondary"} disabled={form.processing}>
            {t("auth-send-link")}
          </Button>
        </div>
      </form>
      <p className="auth__links">
        <Link href={ACCOUNT_URL}>{t("site-account-title")}</Link>
      </p>
    </>
  );
}
