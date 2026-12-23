import type { Translate } from "../hooks/useMessages";
import { writeDate } from "./written";

function formatWith(iso: string, locale: string | undefined, options: Intl.DateTimeFormatOptions): string {
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? iso : writeDate(date, locale, options);
}

export const UTC = "UTC";

const known = new Map<string, boolean>();

/** `zone` where this browser knows it, else UTC. */
export function knownZone(zone: string): string {
  let is = known.get(zone);
  if (is === undefined) {
    try {
      writeDate(new Date(0), "en", { timeZone: zone });
      is = true;
    } catch {
      is = false;
    }
    known.set(zone, is);
  }
  return is ? zone : UTC;
}

/**
 * A human-readable date and time for an RFC 3339 timestamp (the input if unparsable) on the clock
 * of `zone` (UTC is said beside it), or on the reader's own when that is `undefined`. `locale` is
 * the page's language (the browser's when omitted). On a page, `zone` is what `useClock` returns.
 */
export function formatDateTime(iso: string, locale?: string, zone?: string): string {
  const timeZone = zone === undefined ? undefined : knownZone(zone);
  const shown = formatWith(iso, locale, { dateStyle: "medium", timeStyle: "short", timeZone });
  return timeZone === UTC && shown !== iso ? `${shown} UTC` : shown;
}

/** The date alone, on the same clock as {@link formatDateTime}. */
export function formatDate(iso: string, locale?: string, zone?: string): string {
  return formatWith(iso, locale, { dateStyle: "medium", timeZone: zone === undefined ? undefined : knownZone(zone) });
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

/** Whether `iso` is less than a minute before `now`; clocks may differ by some seconds. */
export function isJustNow(iso: string, now: Date = new Date()): boolean {
  const seconds = (now.getTime() - new Date(iso).getTime()) / 1000;
  return seconds > -5 && seconds < 60;
}

/** `menu_link` → `Menu link`. */
export function humanize(key: string): string {
  const words = key.replace(/[_-]+/g, " ").trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** A key derived from a human label: `Blog post!` → `blog_post`. */
export function toKey(label: string): string {
  const name = label
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "_")
    .replace(/^[^a-z]+/, "")
    .replace(/_+$/, "");
  return name.slice(0, 64);
}

/** Pattern for keys (lowercase letter first, then letters, digits, underscores). */
export const KEY_PATTERN = "[a-z][a-z0-9_]{0,63}";

/** What the clock of `zone` (the reader's own when `undefined`) shows at `date`, as if it were UTC. */
function wallClock(date: Date, zone: string | undefined): number {
  if (zone === undefined) {
    return Date.UTC(date.getFullYear(), date.getMonth(), date.getDate(), date.getHours(), date.getMinutes());
  }
  const shown = writeDate(date, "en-US", {
    timeZone: knownZone(zone),
    hourCycle: "h23",
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
  const [month = NaN, day = NaN, year = NaN, hour = NaN, minute = NaN] = (shown.match(/\d+/g) ?? []).map(Number);
  return Date.UTC(year, month - 1, day, hour, minute);
}

/** RFC 3339 → the `YYYY-MM-DDTHH:mm` a `datetime-local` input expects, on the clock of `zone` ("" if invalid). */
export function toLocalInput(iso: string, zone?: string): string {
  const date = new Date(iso);
  return iso === "" || Number.isNaN(date.getTime()) ? "" : new Date(wallClock(date, zone)).toISOString().slice(0, 16);
}

/**
 * A `datetime-local` value on the clock of `zone` (the reader's own when `undefined`) → RFC 3339
 * in UTC ("" when empty or invalid). A time that a clock change repeats is the earlier one; one
 * that it skips is an hour later.
 */
export function fromLocalInput(local: string, zone?: string): string {
  const wall = Date.parse(`${local}Z`);
  if (local === "" || Number.isNaN(wall)) {
    return "";
  }
  if (zone === undefined) {
    return new Date(local).toISOString();
  }
  const offsetAt = (time: number): number => wallClock(new Date(time), zone) - Math.floor(time / 60_000) * 60_000;
  // The offsets in force a day before and a day after: one of them is that of the time meant.
  const before = wall - offsetAt(wall - 86_400_000);
  const after = wall - offsetAt(wall + 86_400_000);
  const found = [before, after].filter((time) => time + offsetAt(time) === wall);
  return new Date(found.length === 0 ? before : Math.min(...found)).toISOString();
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
