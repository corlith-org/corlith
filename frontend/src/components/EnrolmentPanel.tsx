import type { ReactNode, SubmitEvent } from "react";
import { useAppForm } from "../hooks/useAppForm";
import { useT } from "../hooks/useMessages";
import type { PasswordPayload, TwoStepEnrolment } from "../types/contract";
import { Button } from "./Button";
import { Notice } from "./display";
import { Field } from "./Field";
import { TextInput } from "./inputs";
import { QrCode } from "./QrCode";

export interface EnrolmentPanelProps {
  /** The new authenticator's secret: only in the one response that started the setup. */
  enrolment: TwoStepEnrolment | null;
  /** Where the confirming code is posted. */
  action: string;
  submitLabel: string;
  /** Ask for the current password with the code (the security page). */
  askPassword?: boolean;
  /** Extra actions beside the submit button (such as cancelling). */
  actions?: ReactNode;
}

/** The secret in groups of four, for typing it into an app by hand. */
export function groupSecret(secret: string): string {
  return secret.replace(/(.{4})(?=.)/g, "$1 ");
}

/**
 * Setting up an authenticator: the QR code, the secret as text, and the field for a current
 * code that proves the app has it. Shared by the sign-in setup and the security page. The
 * secret is shown once: later visits only ask for the code (or to start again).
 */
export function EnrolmentPanel({ enrolment, action, submitLabel, askPassword = false, actions }: EnrolmentPanelProps) {
  const t = useT();
  const form = useAppForm<Required<PasswordPayload>>({ password: "", otp: "" });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", action, {
      preserveState: "errors",
      onFinish: () => {
        form.set("otp", "");
        form.set("password", "");
      },
    });
  };
  const ready = form.data.otp !== "" && (!askPassword || form.data.password !== "");
  return (
    <section className="enrolment" aria-label={t("auth-enrol-label")}>
      {enrolment === null ? (
        <Notice level="info" title={t("auth-enrol-pending-title")}>
          {t("auth-enrol-pending")}
        </Notice>
      ) : (
        <>
          <p>{t("auth-enrol-scan")}</p>
          <QrCode modules={enrolment.qr.modules} />
          <p>{t("auth-enrol-manual", { issuer: enrolment.issuer, account: enrolment.account })}</p>
          <p>
            <code className="enrolment__secret" aria-label={t("auth-enrol-key")}>
              {groupSecret(enrolment.secret)}
            </code>
          </p>
          <p>{t("auth-enrol-once")}</p>
        </>
      )}
      <form className="form" aria-label={t("auth-enrol-confirm")} onSubmit={onSubmit}>
        <Field id="enrol-otp" label={t("auth-code")} description={t("auth-enrol-code-description")} errors={form.error("otp")} required>
          {(control) => (
            <TextInput
              {...control}
              autoComplete="one-time-code"
              inputMode="numeric"
              value={form.data.otp}
              onValueChange={(otp) => {
                form.set("otp", otp);
              }}
            />
          )}
        </Field>
        {askPassword && (
          <Field id="enrol-password" label={t("auth-enrol-password")} description={t("auth-enrol-password-description")} errors={form.error("password")} required>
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
        )}
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing || !ready}>
            {submitLabel}
          </Button>
          {actions}
        </div>
      </form>
    </section>
  );
}
