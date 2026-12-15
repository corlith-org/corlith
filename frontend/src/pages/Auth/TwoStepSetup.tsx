import { router } from "@inertiajs/react";
import { Button } from "../../components/Button";
import { EnrolmentPanel } from "../../components/EnrolmentPanel";
import { Notice } from "../../components/display";
import { PageHeader } from "../../components/PageHeader";
import { TWO_STEP_CANCEL_URL, TWO_STEP_SETUP_URL } from "../../lib/routes";
import type { TwoStepSetupProps } from "../../types/contract";

/** Signing in when the account's role requires two-step sign-in and it has no authenticator yet. */
export default function TwoStepSetup({ enrolment }: TwoStepSetupProps) {
  return (
    <>
      <PageHeader title="Set up two-step sign-in" />
      <Notice level="info">This site requires two-step sign-in for your account. Set up an authenticator app to finish signing in.</Notice>
      <EnrolmentPanel
        enrolment={enrolment}
        action={TWO_STEP_SETUP_URL}
        submitLabel="Turn on and sign in"
        actions={
          <Button
            onClick={() => {
              router.post(TWO_STEP_CANCEL_URL);
            }}
          >
            Cancel and start over
          </Button>
        }
      />
    </>
  );
}
