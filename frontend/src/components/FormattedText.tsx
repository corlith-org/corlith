import type { SafeHtml } from "../types/contract";
import { cx } from "../lib/cx";

/** Whether `value` is a {@link SafeHtml} prop (`{ safe_html: string }` and nothing else). */
export function isSafeHtml(value: unknown): value is SafeHtml {
  return (
    typeof value === "object" &&
    value !== null &&
    !Array.isArray(value) &&
    Object.keys(value).length === 1 &&
    typeof (value as { safe_html?: unknown }).safe_html === "string"
  );
}

/**
 * Formatted text the server rendered and sanitised, placed as the content of this
 * component's own `div` — the only place the frontend inserts markup (a lint rule refuses
 * the property everywhere else, and a test checks the source). It takes a `SafeHtml` prop
 * only: a string never reaches it, and the markup never goes into an attribute, a title or
 * a script.
 */
export function FormattedText({ html, className }: { html: SafeHtml; className?: string }) {
  return <div className={cx("formatted-text", className)} dangerouslySetInnerHTML={{ __html: html.safe_html }} />;
}
