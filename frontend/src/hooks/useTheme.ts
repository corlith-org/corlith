import { usePage } from "@inertiajs/react";
import { useEffect, useLayoutEffect } from "react";
import { normaliseTheme, syncStyles } from "../lib/theme";
import type { ThemeProp } from "../types/contract";

/** The `theme` shared prop of this page (the built-in look where the server sends none). */
export function useTheme(): ThemeProp {
  const props: Record<string, unknown> = usePage().props;
  return normaliseTheme(props.theme);
}

/** The `page_styles` prop of this page (`PageStyles`); nothing where no part of it has a design. */
export function usePageStyles(): unknown {
  const props: Record<string, unknown> = usePage().props;
  return props.page_styles;
}

/** A layout effect in the browser (before paint); a plain effect, which never runs, on the server. */
const useBeforePaint = typeof document === "undefined" ? useEffect : useLayoutEffect;

/**
 * Keep the theme stylesheet links of the document `hrefs` (after client-side visits; a full page
 * load already carries them from the server). The admin passes none, which removes them. Synced
 * before the browser paints the new page, so no frame of a credential page shows the public
 * pages' sheets (fourteenth review E12).
 */
export function useThemeStyles(hrefs: readonly string[]): void {
  const key = hrefs.join("\n");
  useBeforePaint(() => {
    syncStyles(document, key === "" ? [] : key.split("\n"));
  }, [key]);
}
