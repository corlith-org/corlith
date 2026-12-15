import { usePage } from "@inertiajs/react";
import { useEffect } from "react";
import { normaliseTheme, syncStyles } from "../lib/theme";
import type { ThemeProp } from "../types/contract";

/** The `theme` shared prop of this page (the built-in look where the server sends none). */
export function useTheme(): ThemeProp {
  const props: Record<string, unknown> = usePage().props;
  return normaliseTheme(props.theme);
}

/**
 * Keep the theme stylesheet links of the document `hrefs` (after client-side visits; a full page
 * load already carries them from the server). The admin passes none, which removes them.
 */
export function useThemeStyles(hrefs: readonly string[]): void {
  const key = hrefs.join("\n");
  useEffect(() => {
    syncStyles(document, key === "" ? [] : key.split("\n"));
  }, [key]);
}
