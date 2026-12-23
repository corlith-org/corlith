/** The CSRF token for requests the app makes itself; Inertia reads the same cookie (`csrf.ts`). */
export const XSRF_COOKIE = "XSRF-TOKEN";
export const XSRF_HEADER = "X-XSRF-TOKEN";

/** The CSRF token mirrored from the `XSRF-TOKEN` cookie, or `null` without one. */
export function xsrfToken(cookies: string = document.cookie): string | null {
  for (const part of cookies.split(";")) {
    const [name, ...value] = part.trim().split("=");
    if (name === XSRF_COOKIE) {
      try {
        return decodeURIComponent(value.join("="));
      } catch {
        return null;
      }
    }
  }
  return null;
}
