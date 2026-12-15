export type QueryValue = string | number | null | undefined;

/** `path` with the non-empty `query` values appended (empty strings and nullish are dropped). */
export function buildUrl(path: string, query: Record<string, QueryValue> = {}): string {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query)) {
    if (value !== undefined && value !== null && value !== "") {
      params.set(key, String(value));
    }
  }
  const search = params.toString();
  return search === "" ? path : `${path}?${search}`;
}

/** The path part of a URL (no query or fragment). */
export function pathOf(url: string): string {
  return url.split(/[?#]/, 1)[0] ?? "";
}

const PLUGIN_ID = /^[a-z0-9][a-z0-9_-]*$/;
/** `MAX_HREF_LEN` in the plugin SDK. */
const MAX_HREF_LEN = 2048;
// Rust's `char::is_control` / `char::is_whitespace`, plus backslashes.
const FORBIDDEN = /[\s\p{Cc}\\]/u;
const SEGMENT = /^[A-Za-z0-9._~-]+$/;

/** Where plugin `pluginId`'s routes are mounted: `/plugins/<id>/`. */
export function pluginMount(pluginId: string): string {
  return `/plugins/${pluginId}/`;
}

/**
 * Resolve a link or form action from a plugin (UI document or manifest route) to a
 * same-origin path inside the plugin's mount, or `null` when it would leave it.
 *
 * Mirrors `check_href` in `sdk/corlith-plugin-sdk/src/ui.rs`: accepted are relative
 * references (`items/42?page=2`, `?page=2`, `""`) and absolute paths starting with the mount.
 * Rejected are schemes (`javascript:`), protocol-relative `//`, other absolute paths, empty,
 * `.` and `..` segments, percent-encoding in the path, backslashes, whitespace and control
 * characters.
 */
export function resolvePluginHref(pluginId: string, href: unknown): string | null {
  if (typeof href !== "string" || !PLUGIN_ID.test(pluginId) || href.length > MAX_HREF_LEN || FORBIDDEN.test(href)) {
    return null;
  }
  const mount = pluginMount(pluginId);
  const pathEnd = href.search(/[?#]/);
  const path = pathEnd === -1 ? href : href.slice(0, pathEnd);
  const suffix = href.slice(path.length);
  let relative: string;
  if (path.startsWith(mount)) {
    relative = path.slice(mount.length);
  } else if (path.startsWith("/")) {
    return null;
  } else {
    relative = path;
  }
  if (relative !== "") {
    const trimmed = relative.endsWith("/") ? relative.slice(0, -1) : relative;
    for (const segment of trimmed.split("/")) {
      if (segment === "." || segment === ".." || !SEGMENT.test(segment)) {
        return null;
      }
    }
  }
  return `${mount}${relative}${suffix}`;
}

/** `value` when it is an absolute http(s) URL (safe to use as a link target), else `null`. */
export function safeExternalUrl(value: string): string | null {
  try {
    const url = new URL(value);
    return url.protocol === "http:" || url.protocol === "https:" ? url.href : null;
  } catch {
    return null;
  }
}
