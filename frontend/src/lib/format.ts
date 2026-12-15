const DATE_TIME = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

/** A human-readable local date and time for an RFC 3339 timestamp (the input if unparsable). */
export function formatDateTime(iso: string): string {
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? iso : DATE_TIME.format(date);
}

const UTC_DATE_TIME = new Intl.DateTimeFormat("en", { dateStyle: "medium", timeStyle: "short", timeZone: "UTC" });

/**
 * The same timestamp in a fixed locale and UTC: what a server-rendered page shows until the
 * browser takes over (the server cannot know the visitor's locale or time zone, and hydration
 * needs identical markup on both sides).
 */
export function formatDateTimeUtc(iso: string): string {
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? iso : `${UTC_DATE_TIME.format(date)} UTC`;
}

const DATE = new Intl.DateTimeFormat(undefined, { dateStyle: "medium" });
const UTC_DATE = new Intl.DateTimeFormat("en", { dateStyle: "medium", timeZone: "UTC" });

/** A human-readable local date for an RFC 3339 timestamp (the input if unparsable). */
export function formatDate(iso: string): string {
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? iso : DATE.format(date);
}

/** The date in a fixed locale and UTC (server-rendered markup; see {@link formatDateTimeUtc}). */
export function formatDateUtc(iso: string): string {
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? iso : UTC_DATE.format(date);
}

const RELATIVE = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });
const UNITS: [Intl.RelativeTimeFormatUnit, number][] = [
  ["year", 365 * 24 * 3600],
  ["month", 30 * 24 * 3600],
  ["week", 7 * 24 * 3600],
  ["day", 24 * 3600],
  ["hour", 3600],
  ["minute", 60],
  ["second", 1],
];

/** "3 days ago", "in 2 hours": `iso` relative to `now` (the input if unparsable). */
export function formatRelative(iso: string, now: Date = new Date()): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) {
    return iso;
  }
  const seconds = Math.round((date.getTime() - now.getTime()) / 1000);
  for (const [unit, size] of UNITS) {
    if (Math.abs(seconds) >= size || unit === "second") {
      return RELATIVE.format(Math.round(seconds / size), unit);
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

/** `8 MB`, `512 KB`, `100 bytes` (powers of 1024, as browsers report file sizes). */
export function formatBytes(bytes: number): string {
  const kib = 1024;
  const mib = kib * kib;
  if (bytes >= mib) {
    const value = bytes / mib;
    return `${Number.isInteger(value) ? value : value.toFixed(1)} MB`;
  }
  if (bytes >= kib) {
    return `${Math.floor(bytes / kib)} KB`;
  }
  return `${bytes} bytes`;
}

/** Why `file` cannot be uploaded because it is over `limit` bytes, or `null`. */
export function tooLargeMessage(file: File | null, limit: number): string | null {
  if (file === null || file.size <= limit) {
    return null;
  }
  return `This file is ${formatBytes(file.size)}; the site accepts files up to ${formatBytes(limit)}.`;
}
