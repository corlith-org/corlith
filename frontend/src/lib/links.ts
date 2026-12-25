/** Where a link in a text may lead. Public pages ask this too, so it is apart from what edits texts (`composition.ts`). */
import type { Translate } from "../hooks/useMessages";

/** Characters no address may contain: spaces, controls, backslashes, invisible and reordering ones. */
function unsafeInAddress(char: string): boolean {
  const code = char.codePointAt(0) ?? 0;
  return (
    /\s/.test(char) ||
    char === "\\" ||
    code < 0x20 ||
    (code >= 0x7f && code <= 0x9f) ||
    (code >= 0x200b && code <= 0x200f) ||
    (code >= 0x202a && code <= 0x202e) ||
    (code >= 0x2060 && code <= 0x2064) ||
    (code >= 0x2066 && code <= 0x2069) ||
    code === 0xfeff
  );
}

/** Why `href` cannot be a link under `rules`, if it cannot (the server checks it again). */
export function linkProblem(href: string, rules: { readonly schemes: readonly string[]; readonly relative: boolean }, t: Translate): string | null {
  const text = href.trim();
  if (text === "" || text.length > 2048 || Array.from(text).some(unsafeInAddress)) {
    return t("ui-link-invalid");
  }
  const lower = text.toLowerCase();
  for (const scheme of ["https", "http", "mailto"]) {
    if (lower.startsWith(`${scheme}:`)) {
      if (!rules.schemes.includes(scheme)) {
        return t("ui-link-scheme", { scheme });
      }
      if (scheme === "mailto") {
        return /^mailto:[^/<>"]+@[^/<>"]+$/i.test(text) ? null : t("ui-link-invalid-email");
      }
      return /^https?:\/\/[^/?#@:]+/i.test(text) ? null : t("ui-link-invalid-web");
    }
  }
  if (text.startsWith("/") && !text.startsWith("//")) {
    return rules.relative ? null : t("ui-link-relative");
  }
  return t("ui-link-unknown");
}
