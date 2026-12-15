import { ChoosePassword } from "../../components/ChoosePassword";
import { RESET_PASSWORD_URL } from "../../lib/routes";
import type { TokenPageProps } from "../../types/contract";

/** Choose a new password with the link mailed by the reset request. */
export default function ResetPassword({ token }: TokenPageProps) {
  return (
    <ChoosePassword
      title="Choose a new password"
      action={RESET_PASSWORD_URL}
      path={RESET_PASSWORD_URL}
      token={token}
      submitLabel="Change password"
      newLink="forgot"
    />
  );
}
