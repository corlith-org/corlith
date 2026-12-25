// Plugin documents are untrusted JSON. The host validates them against the SDK's serde types,
// but every value is checked again here, and strings are only ever rendered as React text.
import { pluginMount, resolvePluginHref, safeExternalUrl } from "../../lib/url";

export type Untrusted = Record<string, unknown>;

/** At most this many children of one node, rows, items or fields are drawn (`MAX_ELEMENTS`). */
export const MAX_CHILDREN = 5000;

export const isRecord = (value: unknown): value is Untrusted =>
  typeof value === "object" && value !== null && !Array.isArray(value);

export const text = (value: unknown): string => (typeof value === "string" ? value : "");

export const list = (value: unknown): unknown[] => (Array.isArray(value) ? value.slice(0, MAX_CHILDREN) : []);

export const records = (value: unknown): Untrusted[] => list(value).filter(isRecord);

export const number = (value: unknown): number | undefined =>
  typeof value === "number" && Number.isFinite(value) ? value : undefined;

/** `value` as a whole number from `min` to `max`. */
export const whole = (value: unknown, min: number, max: number): number =>
  Math.min(max, Math.max(min, Math.trunc(number(value) ?? min)));

// Control characters, whitespace and backslashes: nothing the host sends has them.
const FORBIDDEN = /[\s\p{Cc}\\]/u;
/** A heading of the page it is on (`page.outline`). */
const ANCHOR = /^#text-[a-z0-9-]{1,80}$/;

/** `value` when it is a path of this site, else `null`. */
export function sitePath(value: unknown): string | null {
  return typeof value === "string" && value.startsWith("/") && !value.startsWith("//") && !FORBIDDEN.test(value) ? value : null;
}

// `check_contact` of the SDK, less its lengths: one number, or one address with a subject and a body.
const CONTACT = /^(?:tel:\+?\d+(?:-\d+)*|mailto:(?:[A-Za-z0-9._+-]+@[A-Za-z0-9.-]+)?(?:\?(?:subject|body)=[A-Za-z0-9%._~-]+(?:&(?:subject|body)=[A-Za-z0-9%._~-]+)?)?)$/;

export interface Destination {
  href: string;
  /** The other site it leads to, if it does. */
  host: string | null;
  /** It opens a mail or a call, not a page. */
  contact?: boolean;
}

/**
 * Where a link of a plugin leads: a path of this site, a page below the plugin's own address, or
 * another site over https, or a heading of the page it is on. `null`: shown as text, never followed.
 */
export function destination(pluginId: string, value: unknown): Destination | null {
  if (typeof value === "string" && value.startsWith("https://")) {
    const external = FORBIDDEN.test(value) ? null : safeExternalUrl(value);
    return external === null ? null : { href: external, host: new URL(external).host };
  }
  if (typeof value === "string" && ANCHOR.test(value)) {
    return { href: value, host: null };
  }
  if (typeof value === "string" && CONTACT.test(value)) {
    return { href: value, host: null, contact: true };
  }
  const href = sitePath(value) ?? resolvePluginHref(pluginId, value);
  return href === null ? null : { href, host: null };
}

/**
 * Where a form or an action is sent. What changes something goes only to the plugin's own
 * address, which may have a language before it; a search (`GET`) may be a page of the site.
 */
export function submission(pluginId: string, value: unknown, get: boolean): string | null {
  const path = sitePath(value);
  if (path === null) {
    return resolvePluginHref(pluginId, value);
  }
  if (get) {
    return path;
  }
  const mount = pluginMount(pluginId);
  const own = path.startsWith(mount) ? path : path.replace(/^\/[A-Za-z0-9-]{2,35}(?=\/)/, "");
  return own.startsWith(mount) && resolvePluginHref(pluginId, own) !== null ? path : null;
}
