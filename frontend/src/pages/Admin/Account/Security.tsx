import { router } from "@inertiajs/react";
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
        <Field id={`${id}-password`} label="Your current password" description={description} errors={form.error("password")} required>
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
export default function AccountSecurity({ two_step, enrolment, recovery_codes }: AccountSecurityProps) {
  const { enrolled, enrolled_at, recovery_codes_left, required, setup_in_progress } = two_step;
  return (
    <>
      <PageHeader title="Sign-in security" description="Two-step sign-in asks for a code from an authenticator app as well as your password." />
      {recovery_codes !== null && <RecoveryCodes codes={recovery_codes} />}
      <h2>Two-step sign-in</h2>
      <p>
        Status: <Badge tone={enrolled ? "success" : "neutral"}>{enrolled ? "On" : "Off"}</Badge>
      </p>
      {enrolled && enrolled_at !== null && (
        <p>
          Authenticator set up <Time value={enrolled_at} />. Recovery codes left: {recovery_codes_left}.
        </p>
      )}
      {required && (
        <Notice level="info" title="Required by your role">
          One of your roles requires two-step sign-in, so you cannot do without it: you can replace your authenticator, not remove it.
        </Notice>
      )}
      {enrolment === null && !setup_in_progress ? (
        <StepUpForm
          id="begin"
          heading={enrolled ? "Replace the authenticator" : "Set up an authenticator"}
          description="Confirm it is you before a new authenticator is made. Any authenticator you have stays in force until the new one is confirmed."
          submitLabel={enrolled ? "Replace authenticator" : "Set up authenticator"}
          method="post"
          url={ACCOUNT_TWO_STEP_URL}
          variant="primary"
          secondStep={enrolled}
        />
      ) : (
        <EnrolmentPanel
          enrolment={enrolment}
          action={ACCOUNT_TWO_STEP_CONFIRM_URL}
          submitLabel="Turn on"
          askPassword
          actions={
            <Button
              onClick={() => {
                router.post(ACCOUNT_TWO_STEP_CANCEL_URL);
              }}
            >
              Cancel setup
            </Button>
          }
        />
      )}
      {enrolled && (
        <>
          <StepUpForm
            id="codes"
            heading="Make new recovery codes"
            description="The codes you have now stop working."
            submitLabel="Make new codes"
            method="post"
            url={ACCOUNT_RECOVERY_CODES_URL}
            confirm={{ title: "Make new recovery codes?", message: "The recovery codes you have now stop working at once." }}
            secondStep
          />
          {!required && (
            <StepUpForm
              id="remove"
              heading="Remove the authenticator"
              description="Sign-in goes back to the password alone."
              submitLabel="Remove authenticator"
              method="delete"
              url={ACCOUNT_TWO_STEP_URL}
              variant="danger"
              confirm={{
                title: "Remove the authenticator?",
                message: "Signing in will need only your password, and your recovery codes stop working.",
              }}
              secondStep
            />
          )}
        </>
      )}
    </>
  );
}
