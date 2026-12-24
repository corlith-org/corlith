import { router } from "@inertiajs/react";
import { useEffect } from "react";

/**
 * Take the query (a one-time token) out of the address bar, leaving `path`.
 *
 * After every render, not only the first: a refused form redirects back to the link's URL. Through
 * the router, so its idea of the page's URL (which it writes back to the history) loses the token
 * too; one tick later, once it has finished starting.
 */
export function useTokenFreeAddress(path: string): void {
  useEffect(() => {
    if (window.location.search === "") {
      return undefined;
    }
    const timer = window.setTimeout(() => {
      router.replace({ url: path, preserveState: true, preserveScroll: true });
    }, 0);
    return () => {
      window.clearTimeout(timer);
    };
  });
}
