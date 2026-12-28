import { Link } from "@inertiajs/react";
import { SignInSecurity } from "../../components/SignInSecurity";
import { useT } from "../../hooks/useMessages";
import { ACCOUNT_URL } from "../../lib/routes";
import type { AccountSecurityProps } from "../../types/contract";

/** The signed-in account's sign-in security, on the site: for people without the administration too. */
export default function Security(props: AccountSecurityProps) {
  const t = useT();
  return (
    <>
      <SignInSecurity {...props} place="site" />
      <p className="auth__links">
        <Link href={ACCOUNT_URL}>{t("site-account-title")}</Link>
      </p>
    </>
  );
}
