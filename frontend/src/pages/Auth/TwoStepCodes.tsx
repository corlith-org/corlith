import { ButtonLink } from "../../components/Button";
import { PageHeader } from "../../components/PageHeader";
import { RecoveryCodes } from "../../components/RecoveryCodes";
import type { TwoStepCodesProps } from "../../types/contract";

/** The recovery codes made when two-step sign-in was set up at sign-in: shown once. */
export default function TwoStepCodes({ recovery_codes, continue_url }: TwoStepCodesProps) {
  return (
    <>
      <PageHeader title="Two-step sign-in is on" description="You are signed in." />
      <RecoveryCodes codes={recovery_codes} />
      <p>
        <ButtonLink variant="primary" href={continue_url}>
          Continue
        </ButtonLink>
      </p>
    </>
  );
}
