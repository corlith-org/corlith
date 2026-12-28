import { SignInSecurity } from "../../../components/SignInSecurity";
import type { AccountSecurityProps } from "../../../types/contract";

/** The signed-in account's sign-in security, in the administration. */
export default function AccountSecurity(props: AccountSecurityProps) {
  return <SignInSecurity {...props} place="admin" />;
}
