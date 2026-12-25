/** The editor's own light or dark, whatever the computer's is. The page being designed keeps its own. */
import { useLayoutEffect } from "react";
import type { Prefs } from "./prefs";

export function useScheme(scheme: Prefs["scheme"]): void {
  useLayoutEffect(() => {
    const root = document.documentElement;
    if (scheme === "system") {
      return;
    }
    root.setAttribute("data-design-scheme", scheme);
    return () => {
      root.removeAttribute("data-design-scheme");
    };
  }, [scheme]);
}
