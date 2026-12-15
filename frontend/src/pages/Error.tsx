import { Link } from "@inertiajs/react";
import { PageHeader } from "../components/PageHeader";
import type { ErrorProps } from "../types/contract";

const HEADINGS: Record<number, string> = {
  403: "Access denied",
  404: "Page not found",
  419: "Page expired",
  429: "Too many requests",
  500: "Server error",
  503: "Service unavailable",
};

export default function ErrorPage({ status, message }: ErrorProps) {
  // Status 0: no HTTP response arrived (see `handleNetworkError`).
  const heading = status === 0 ? "No response from the server" : (HEADINGS[status] ?? "Something went wrong");
  return (
    <div className="error-page">
      <PageHeader title={heading} description={status === 0 ? undefined : `Error ${String(status)}`} />
      <p>{message}</p>
      <p>
        <Link href="/">Go to the home page</Link>
      </p>
    </div>
  );
}
