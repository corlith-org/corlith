import { ButtonLink } from "../../components/Button";
import { PageHeader } from "../../components/PageHeader";
import { useT } from "../../hooks/useMessages";
import { RecoveryCodes } from "../../components/RecoveryCodes";
import type { TwoStepCodesProps } from "../../types/contract";

/** The recovery codes made when two-step sign-in was set up at sign-in: shown once. */
export default function TwoStepCodes({ recovery_codes, continue_url }: TwoStepCodesProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={t("auth-twostep-codes-title")} description={t("auth-twostep-codes-description")} />
      <RecoveryCodes codes={recovery_codes} />
      <p>
        <ButtonLink variant="primary" href={continue_url}>
          {t("auth-continue")}
        </ButtonLink>
      </p>
    </>
  );
}
