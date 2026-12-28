import { ChoosePassword } from "../../components/ChoosePassword";
import { useT } from "../../hooks/useMessages";
import { VERIFY_URL } from "../../lib/routes";
import type { TokenPageProps } from "../../types/contract";

/** Finish signing up: confirm the address (the link proves it), choose a username and a password, and whether to get update emails. */
export default function Verify({ token }: TokenPageProps) {
  const t = useT();
  return (
    <ChoosePassword
      title={t("auth-verify-title")}
      signingUp
      action={VERIFY_URL}
      path={VERIFY_URL}
      token={token}
      submitLabel={t("auth-verify-submit")}
      newLink="register"
    />
  );
}
