import { Link } from "@inertiajs/react";
import { PageHeader } from "../../components/PageHeader";
import { useT } from "../../hooks/useMessages";
import type { SiteClosedProps } from "../../types/contract";

/**
 * What a visitor sees of a page a plugin closed: the item's title and summary, a message, and the
 * ways in. The password is asked for on a page of its own, which no theme styles and which may
 * post: this one holds no form.
 */
export default function SiteClosed({ message, summary, pass, sign_in: signIn }: SiteClosedProps) {
  const t = useT();
  return (
    <article className="closed">
      <PageHeader title={summary?.title ?? t("site-closed-title")} />
      {summary !== null && summary.text !== "" && <p>{summary.text}</p>}
      <p>{message ?? t("site-closed-body")}</p>
      {(pass !== null || signIn !== null) && (
        <ul>
          {pass !== null && (
            <li>
              <Link href={pass}>{t("site-closed-password")}</Link>
            </li>
          )}
          {signIn !== null && (
            <li>
              <Link href={signIn}>{t("site-closed-sign-in")}</Link>
            </li>
          )}
        </ul>
      )}
    </article>
  );
}
