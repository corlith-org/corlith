import { router } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../components/Button";
import { EnrolmentPanel } from "../../components/EnrolmentPanel";
import { Notice } from "../../components/display";
import { Field } from "../../components/Field";
import { TextInput } from "../../components/inputs";
import { PageHeader } from "../../components/PageHeader";
import { useAppForm } from "../../hooks/useAppForm";
import { TWO_STEP_CANCEL_URL, TWO_STEP_SETUP_URL } from "../../lib/routes";
import type { TwoStepPayload, TwoStepSetupProps } from "../../types/contract";

function StartOver() {
  return (
    <Button
      onClick={() => {
        router.post(TWO_STEP_CANCEL_URL);
      }}
    >
      Cancel and start over
    </Button>
  );
}

/** The enrolment code: proof, beyond the password, that the sign-in is the account's owner. */
function ProofForm({ mailed }: { mailed: boolean }) {
  const form = useAppForm<TwoStepPayload>({ otp: "" });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", TWO_STEP_SETUP_URL, {
      onError: () => {
        form.set("otp", "");
      },
    });
  };
  return (
    <form className="form" aria-label="Confirm it is you" onSubmit={onSubmit}>
      <Field
        id="enrolment-code"
        label="Enrolment code"
        description={
          mailed
            ? "We sent a code to your email address. It works once, for 15 minutes."
            : "Ask an administrator of this site for an enrolment code. It works once."
        }
        errors={form.error("otp")}
        required
      >
        {(control) => (
          <TextInput
            {...control}
            autoComplete="one-time-code"
            inputMode="text"
            autoCapitalize="characters"
            spellCheck={false}
            value={form.data.otp}
            onValueChange={(otp) => {
              form.set("otp", otp);
            }}
          />
        )}
      </Field>
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={form.processing || form.data.otp === ""}>
          Continue
        </Button>
        <StartOver />
      </div>
    </form>
  );
}

/** Signing in when the account's role requires two-step sign-in and it has no authenticator yet. */
export default function TwoStepSetup({ stage, mailed, enrolment }: TwoStepSetupProps) {
  return (
    <>
      <PageHeader title="Set up two-step sign-in" />
      <Notice level="info">This site requires two-step sign-in for your account. Set up an authenticator app to finish signing in.</Notice>
      {stage === "proof" ? (
        <ProofForm mailed={mailed} />
      ) : (
        <EnrolmentPanel enrolment={enrolment} action={TWO_STEP_SETUP_URL} submitLabel="Turn on and sign in" actions={<StartOver />} />
      )}
    </>
  );
}
