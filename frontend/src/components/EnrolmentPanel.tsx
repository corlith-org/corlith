import type { ReactNode, SubmitEvent } from "react";
import { useAppForm } from "../hooks/useAppForm";
import type { TwoStepEnrolment, TwoStepPayload } from "../types/contract";
import { Button } from "./Button";
import { Field } from "./Field";
import { TextInput } from "./inputs";
import { QrCode } from "./QrCode";

export interface EnrolmentPanelProps {
  enrolment: TwoStepEnrolment;
  /** Where the confirming code is posted. */
  action: string;
  submitLabel: string;
  /** Extra actions beside the submit button (such as cancelling). */
  actions?: ReactNode;
}

/** The secret in groups of four, for typing it into an app by hand. */
export function groupSecret(secret: string): string {
  return secret.replace(/(.{4})(?=.)/g, "$1 ");
}

/**
 * Setting up an authenticator: the QR code, the secret as text, and the field for a current
 * code that proves the app has it. Shared by the sign-in setup and the security page.
 */
export function EnrolmentPanel({ enrolment, action, submitLabel, actions }: EnrolmentPanelProps) {
  const form = useAppForm<TwoStepPayload>({ otp: "" });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", action, {
      preserveState: "errors",
      onFinish: () => {
        form.set("otp", "");
      },
    });
  };
  return (
    <section className="enrolment" aria-label="Set up an authenticator">
      <p>Open an authenticator app on your phone or computer and add an account by scanning this code.</p>
      <QrCode modules={enrolment.qr.modules} />
      <p>
        Cannot scan it? Enter this key by hand for {enrolment.issuer} ({enrolment.account}):
      </p>
      <p>
        <code className="enrolment__secret" aria-label="Setup key">
          {groupSecret(enrolment.secret)}
        </code>
      </p>
      <form className="form" aria-label="Confirm the authenticator" onSubmit={onSubmit}>
        <Field id="enrol-otp" label="Code" description="Then enter the six-digit code the app shows now." errors={form.error("otp")} required>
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
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing || form.data.otp === ""}>
            {submitLabel}
          </Button>
          {actions}
        </div>
      </form>
    </section>
  );
}
