import type { Translate } from "../hooks/useMessages";

const FORMATS = new Map<string, Intl.DateTimeFormat>();

/** A date formatter for `locale` (the browser's when `undefined`) and `options`, kept for reuse. */
function dateFormat(locale: string | undefined, options: Intl.DateTimeFormatOptions): Intl.DateTimeFormat {
  const key = `${locale ?? ""}|${JSON.stringify(options)}`;
  let format = FORMATS.get(key);
  if (format === undefined) {
    format = new Intl.DateTimeFormat(locale, options);
    FORMATS.set(key, format);
  }
  return format;
}

function formatWith(iso: string, locale: string | undefined, options: Intl.DateTimeFormatOptions): string {
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? iso : dateFormat(locale, options).format(date);
}

/**
 * A human-readable local date and time for an RFC 3339 timestamp (the input if unparsable), in
 * `locale` (the page's language; the browser's when omitted) and the browser's time zone.
 */
export function formatDateTime(iso: string, locale?: string): string {
  return formatWith(iso, locale, { dateStyle: "medium", timeStyle: "short" });
}

/**
 * The same timestamp in UTC: what a server-rendered page shows until the browser takes over
 * (the server cannot know the visitor's time zone, and hydration needs identical markup on
 * both sides), in `locale` (the page's language; English when omitted).
 */
export function formatDateTimeUtc(iso: string, locale = "en"): string {
  const date = new Date(iso);
  return Number.isNaN(date.getTime())
    ? iso
    : `${dateFormat(locale, { dateStyle: "medium", timeStyle: "short", timeZone: "UTC" }).format(date)} UTC`;
}

/** A human-readable local date for an RFC 3339 timestamp (the input if unparsable). */
export function formatDate(iso: string, locale?: string): string {
  return formatWith(iso, locale, { dateStyle: "medium" });
}

/** The date in UTC (server-rendered markup; see {@link formatDateTimeUtc}). */
export function formatDateUtc(iso: string, locale = "en"): string {
  return formatWith(iso, locale, { dateStyle: "medium", timeZone: "UTC" });
}

const RELATIVE = new Map<string, Intl.RelativeTimeFormat>();
const UNITS: [Intl.RelativeTimeFormatUnit, number][] = [
  ["year", 365 * 24 * 3600],
  ["month", 30 * 24 * 3600],
  ["week", 7 * 24 * 3600],
  ["day", 24 * 3600],
  ["hour", 3600],
  ["minute", 60],
  ["second", 1],
];

/** "3 days ago", "in 2 hours": `iso` relative to `now` (the input if unparsable), in `locale`. */
export function formatRelative(iso: string, now: Date = new Date(), locale?: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) {
    return iso;
  }
  let relative = RELATIVE.get(locale ?? "");
  if (relative === undefined) {
    relative = new Intl.RelativeTimeFormat(locale, { numeric: "auto" });
    RELATIVE.set(locale ?? "", relative);
  }
  const seconds = Math.round((date.getTime() - now.getTime()) / 1000);
  for (const [unit, size] of UNITS) {
    if (Math.abs(seconds) >= size || unit === "second") {
      return relative.format(Math.round(seconds / size), unit);
    }
  }
  return iso;
}

/** `menu_link` → `Menu link`. */
export function humanize(machineName: string): string {
  const words = machineName.replace(/[_-]+/g, " ").trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** A machine name derived from a human label: `Blog post!` → `blog_post`. */
export function toMachineName(label: string): string {
  const name = label
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "_")
    .replace(/^[^a-z]+/, "")
    .replace(/_+$/, "");
  return name.slice(0, 64);
}

/** Pattern for machine names (lowercase letter first, then letters, digits, underscores). */
export const MACHINE_NAME_PATTERN = "[a-z][a-z0-9_]{0,63}";

const pad = (value: number): string => String(value).padStart(2, "0");

/** RFC 3339 → the local `YYYY-MM-DDTHH:mm` a `datetime-local` input expects ("" if invalid). */
export function toLocalInput(iso: string): string {
  const date = new Date(iso);
  if (iso === "" || Number.isNaN(date.getTime())) {
    return "";
  }
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(
    date.getHours(),
  )}:${pad(date.getMinutes())}`;
}

/** A `datetime-local` value → RFC 3339 in UTC ("" when empty or invalid). */
export function fromLocalInput(local: string): string {
  const date = new Date(local);
  return local === "" || Number.isNaN(date.getTime()) ? "" : date.toISOString();
}

/** `8 MB`, `512 KB`, `100 bytes` (powers of 1024, as browsers report file sizes), in the page's language (`t`). */
export function formatBytes(bytes: number, t: Translate): string {
  const kib = 1024;
  const mib = kib * kib;
  if (bytes >= mib) {
    return t("common-size-megabytes", { value: bytes / mib });
  }
  if (bytes >= kib) {
    return t("common-size-kilobytes", { value: Math.floor(bytes / kib) });
  }
  return t("common-size-bytes", { count: bytes });
}

/** Why `file` cannot be uploaded because it is over `limit` bytes, or `null`. */
export function tooLargeMessage(file: File | null, limit: number, t: Translate): string | null {
  if (file === null || file.size <= limit) {
    return null;
  }
  return t("common-file-too-large", { size: formatBytes(file.size, t), limit: formatBytes(limit, t) });
}
