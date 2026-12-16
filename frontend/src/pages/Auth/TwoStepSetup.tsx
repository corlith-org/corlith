import { router } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../components/Button";
import { EnrolmentPanel } from "../../components/EnrolmentPanel";
import { Notice } from "../../components/display";
import { Field } from "../../components/Field";
import { TextInput } from "../../components/inputs";
import { PageHeader } from "../../components/PageHeader";
import { useAppForm } from "../../hooks/useAppForm";
import { useT } from "../../hooks/useMessages";
import { TWO_STEP_CANCEL_URL, TWO_STEP_SETUP_URL } from "../../lib/routes";
import type { TwoStepPayload, TwoStepSetupProps } from "../../types/contract";

function StartOver() {
  const t = useT();
  return (
    <Button
      onClick={() => {
        router.post(TWO_STEP_CANCEL_URL);
      }}
    >
      {t("auth-cancel-start-over")}
    </Button>
  );
}

/** The enrolment code: proof, beyond the password, that the sign-in is the account's owner. */
function ProofForm({ mailed }: { mailed: boolean }) {
  const t = useT();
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
    <form className="form" aria-label={t("auth-setup-proof")} onSubmit={onSubmit}>
      <Field
        id="enrolment-code"
        label={t("auth-setup-enrolment-code")}
        description={
          mailed ? t("auth-setup-mailed") : t("auth-setup-ask-admin")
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
          {t("auth-continue")}
        </Button>
        <StartOver />
      </div>
    </form>
  );
}

/** Signing in when the account's role requires two-step sign-in and it has no authenticator yet. */
export default function TwoStepSetup({ stage, mailed, enrolment }: TwoStepSetupProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={t("auth-setup-title")} />
      <Notice level="info">{t("auth-setup-required")}</Notice>
      {stage === "proof" ? (
        <ProofForm mailed={mailed} />
      ) : (
        <EnrolmentPanel enrolment={enrolment} action={TWO_STEP_SETUP_URL} submitLabel={t("auth-setup-submit")} actions={<StartOver />} />
      )}
    </>
  );
}
