import { ChoosePassword } from "../../components/ChoosePassword";
import { useT } from "../../hooks/useMessages";
import { VERIFY_URL } from "../../lib/routes";
import type { TokenPageProps } from "../../types/contract";

/** Finish signing up: confirm the address (the link proves it), choose a username and a password, and whether to get update emails. */
export default function Verify({ token, to = null }: TokenPageProps) {
  const t = useT();
  return (
    <ChoosePassword
      title={t("auth-verify-title")}
      signingUp
      action={VERIFY_URL}
      path={VERIFY_URL}
      token={token}
      to={to}
      submitLabel={t("auth-verify-submit")}
      newLink="register"
    />
  );
}
