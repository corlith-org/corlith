import { ChoosePassword } from "../../components/ChoosePassword";
import { useT } from "../../hooks/useMessages";
import { RESET_PASSWORD_URL } from "../../lib/routes";
import type { TokenPageProps } from "../../types/contract";

/** Choose a new password with the link mailed by the reset request. */
export default function ResetPassword({ token }: TokenPageProps) {
  const t = useT();
  return (
    <ChoosePassword
      title={t("auth-reset-title")}
      action={RESET_PASSWORD_URL}
      path={RESET_PASSWORD_URL}
      token={token}
      submitLabel={t("auth-reset-submit")}
      newLink="forgot"
    />
  );
}
