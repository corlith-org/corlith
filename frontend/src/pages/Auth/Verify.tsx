import { ChoosePassword } from "../../components/ChoosePassword";
import { VERIFY_URL } from "../../lib/routes";
import type { TokenPageProps } from "../../types/contract";

/** Finish signing up: confirm the address (the link proves it), choose a username and a password. */
export default function Verify({ token }: TokenPageProps) {
  return (
    <ChoosePassword
      title="Choose your username and password"
      chooseUsername
      action={VERIFY_URL}
      path={VERIFY_URL}
      token={token}
      submitLabel="Confirm and set password"
      newLink="register"
    />
  );
}
