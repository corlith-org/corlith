import { Link, router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { ConfirmDialog } from "../../../components/Dialog";
import { Badge, Notice, Time } from "../../../components/display";
import { EnrolmentPanel } from "../../../components/EnrolmentPanel";
import { Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { RecoveryCodes } from "../../../components/RecoveryCodes";
import { SecondStepField } from "../../../components/SecondStepField";
import { useAppForm, type SubmitMethod } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import {
  ACCOUNT_RECOVERY_CODES_URL,
  ACCOUNT_TWO_STEP_CANCEL_URL,
  ACCOUNT_TWO_STEP_CONFIRM_URL,
  ACCOUNT_TWO_STEP_URL,
} from "../../../lib/routes";
import type { AccountSecurityProps, PasswordPayload } from "../../../types/contract";

interface StepUpFormProps {
  id: string;
  heading: string;
  description: string;
  submitLabel: string;
  method: SubmitMethod;
  url: string;
  variant?: "primary" | "secondary" | "danger";
  /** Ask before sending: the dialog's title and message. */
  confirm?: { title: string; message: string };
  /** The account has an authenticator: a code of it is asked for as well. */
  secondStep: boolean;
}

/**
 * An action that needs the password again — and, while the account has an authenticator, a
 * code of it — (optionally behind a confirmation).
 */
function StepUpForm({ id, heading, description, submitLabel, method, url, variant = "secondary", confirm, secondStep }: StepUpFormProps) {
  const t = useT();
  const form = useAppForm<Required<PasswordPayload>>({ password: "", otp: "" });
  const [asking, setAsking] = useState(false);
  const send = () => {
    form.submit(method, url, {
      preserveState: "errors",
      onFinish: () => {
        form.set("password", "");
        form.set("otp", "");
      },
    });
  };
  const ready = form.data.password !== "" && (!secondStep || form.data.otp !== "");
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (confirm) {
      setAsking(true);
    } else {
      send();
    }
  };
  return (
    <>
      <h2>{heading}</h2>
      <form className="form" aria-label={heading} onSubmit={onSubmit}>
        <Field id={`${id}-password`} label={t("admin-account-your-password")} description={description} errors={form.error("password")} required>
          {(control) => (
            <TextInput
              {...control}
              type="password"
              autoComplete="current-password"
              value={form.data.password}
              onValueChange={(password) => {
                form.set("password", password);
              }}
            />
          )}
        </Field>
        {secondStep && (
          <SecondStepField
            id={`${id}-otp`}
            value={form.data.otp}
            onValueChange={(otp) => {
              form.set("otp", otp);
            }}
            errors={form.error("otp")}
          />
        )}
        <div className="form__actions">
          <Button type="submit" variant={variant} disabled={form.processing || !ready}>
            {submitLabel}
          </Button>
        </div>
      </form>
      {confirm && (
        <ConfirmDialog
          open={asking}
          title={confirm.title}
          message={confirm.message}
          confirmLabel={submitLabel}
          tone={variant === "danger" ? "danger" : "primary"}
          onCancel={() => {
            setAsking(false);
          }}
          onConfirm={() => {
            setAsking(false);
            send();
          }}
        />
      )}
    </>
  );
}

/** The signed-in account's sign-in security: its authenticator app and recovery codes. */
export default function AccountSecurity({ two_step, enrolment, recovery_codes, address }: AccountSecurityProps) {
  const t = useT();
  const { enrolled, enrolled_at, recovery_codes_left, required, setup_in_progress } = two_step;
  return (
    <>
      <PageHeader title={t("admin-account-security-title")} description={t("admin-account-security-description")} />
      {recovery_codes !== null && <RecoveryCodes codes={recovery_codes} />}
      {address !== null && (
        <>
          <h2>{t("auth-address-title")}</h2>
          <p className="account-address">
            <bdi>{address.email}</bdi>{" "}
            <Badge tone={address.confirmed ? "success" : "warning"}>{address.confirmed ? t("auth-address-confirmed") : t("auth-address-unconfirmed")}</Badge>{" "}
            <Link href={address.href}>{t("site-account-address-manage")}</Link>
          </p>
        </>
      )}
      <h2>{t("admin-account-two-step")}</h2>
      <p>
        {t("admin-account-status")} <Badge tone={enrolled ? "success" : "neutral"}>{enrolled ? t("admin-account-on") : t("admin-account-off")}</Badge>
      </p>
      {enrolled && enrolled_at !== null && (
        <p>
          {t("admin-account-set-up")} <Time value={enrolled_at} />{t("admin-account-codes-left", { count: recovery_codes_left })}
        </p>
      )}
      {required && (
        <Notice level="info" title={t("admin-account-required-title")}>
          {t("admin-account-required-message")}
        </Notice>
      )}
      {enrolment === null && !setup_in_progress ? (
        <StepUpForm
          id="begin"
          heading={enrolled ? t("admin-account-replace-heading") : t("admin-account-setup-heading")}
          description={t("admin-account-begin-description")}
          submitLabel={enrolled ? t("admin-account-replace") : t("admin-account-setup")}
          method="post"
          url={ACCOUNT_TWO_STEP_URL}
          variant="primary"
          secondStep={enrolled}
        />
      ) : (
        <EnrolmentPanel
          enrolment={enrolment}
          action={ACCOUNT_TWO_STEP_CONFIRM_URL}
          submitLabel={t("admin-account-turn-on")}
          askPassword
          actions={
            <Button
              onClick={() => {
                router.post(ACCOUNT_TWO_STEP_CANCEL_URL);
              }}
            >
              {t("admin-account-cancel-setup")}
            </Button>
          }
        />
      )}
      {enrolled && (
        <>
          <StepUpForm
            id="codes"
            heading={t("admin-account-codes-heading")}
            description={t("admin-account-codes-description")}
            submitLabel={t("admin-account-codes-submit")}
            method="post"
            url={ACCOUNT_RECOVERY_CODES_URL}
            confirm={{ title: t("admin-account-codes-confirm-title"), message: t("admin-account-codes-confirm-message") }}
            secondStep
          />
          {!required && (
            <StepUpForm
              id="remove"
              heading={t("admin-account-remove-heading")}
              description={t("admin-account-remove-description")}
              submitLabel={t("admin-account-remove")}
              method="delete"
              url={ACCOUNT_TWO_STEP_URL}
              variant="danger"
              confirm={{
                title: t("admin-account-remove-confirm-title"),
                message: t("admin-account-remove-confirm-message"),
              }}
              secondStep
            />
          )}
        </>
      )}
    </>
  );
}
