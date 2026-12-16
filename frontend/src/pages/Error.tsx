import { Link } from "@inertiajs/react";
import { PageHeader } from "../components/PageHeader";
import { useT } from "../hooks/useMessages";
import { messageId } from "../lib/messages";
import type { ErrorProps } from "../types/contract";

const HEADINGS: Record<number, string> = {
  403: messageId("site-error-403"),
  404: messageId("site-error-404"),
  419: messageId("site-error-419"),
  429: messageId("site-error-429"),
  500: messageId("site-error-500"),
  503: messageId("site-error-503"),
};

export default function ErrorPage({ status, message }: ErrorProps) {
  const t = useT();
  // Status 0: no HTTP response arrived (see `handleNetworkError`).
  const heading = status === 0 ? t("site-error-none") : t(HEADINGS[status] ?? messageId("site-error-other"));
  return (
    <div className="error-page">
      <PageHeader title={heading} description={status === 0 ? undefined : t("site-error-status", { status })} />
      <p>{message}</p>
      <p>
        <Link href="/">{t("site-error-home")}</Link>
      </p>
    </div>
  );
}
