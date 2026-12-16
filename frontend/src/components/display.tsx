import { useSyncExternalStore, type ReactNode } from "react";
import { cx } from "../lib/cx";
import { useMessages, useT } from "../hooks/useMessages";
import { formatDate, formatDateTime, formatDateTimeUtc, formatDateUtc, formatRelative } from "../lib/format";

export type Tone = "neutral" | "success" | "info" | "warning" | "danger";

/** A short status label. */
export function Badge({ tone = "neutral", children }: { tone?: Tone; children: ReactNode }) {
  return <span className={`badge badge--${tone}`}>{children}</span>;
}

/** Published / unpublished status of an entity. */
export function PublishedBadge({ published }: { published: boolean }) {
  const t = useT();
  return <Badge tone={published ? "success" : "neutral"}>{published ? t("common-published") : t("common-unpublished")}</Badge>;
}

const subscribeNever = () => () => undefined;

/**
 * Whether this render runs in the browser after hydration: `false` on the server and while
 * hydrating server-rendered markup, `true` otherwise (React re-renders right after hydration).
 */
export function useHydrated(): boolean {
  return useSyncExternalStore(
    subscribeNever,
    () => true,
    () => false,
  );
}

/**
 * A `<time>` element showing a local, human-readable timestamp (`style`: date and time, the
 * date only, or relative to now), in the page's language. Server-rendered markup shows UTC (identical on both sides, so
 * hydration matches) and switches to local (or relative) time once hydrated.
 */
export function Time({ value, style = "date_time" }: { value: string; style?: "date" | "date_time" | "relative" }) {
  const hydrated = useHydrated();
  const { lang } = useMessages();
  let text: string;
  if (style === "date") {
    text = hydrated ? formatDate(value, lang) : formatDateUtc(value, lang);
  } else if (style === "relative" && hydrated) {
    text = formatRelative(value, new Date(), lang);
  } else {
    text = hydrated ? formatDateTime(value, lang) : formatDateTimeUtc(value, lang);
  }
  return <time dateTime={value}>{text}</time>;
}

export type NoticeLevel = "info" | "success" | "warning" | "error";

/**
 * An inline message box. `error` and `warning` notices use `role="alert"` (announced
 * immediately); the others are plain content.
 */
export function Notice({
  level = "info",
  title,
  children,
  className,
}: {
  level?: NoticeLevel;
  title?: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div className={cx("notice", `notice--${level}`, className)} role={level === "error" || level === "warning" ? "alert" : undefined}>
      {title !== undefined && <p className="notice__title">{title}</p>}
      <div className="notice__body">{children}</div>
    </div>
  );
}
