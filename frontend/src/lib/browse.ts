/** Addresses of the pages for browsing plugins. */
import type { BrowseMisfit } from "../types/browse";
import type { Translate } from "../hooks/useMessages";

export const BROWSE_URL = "/admin/browse-plugins";

export function browseUrl(id: string, action?: "install"): string {
  return [BROWSE_URL, encodeURIComponent(id), ...(action === undefined ? [] : [action])].join("/");
}

/** The page of `id` with its review open. */
export function reviewUrl(id: string): string {
  return `/admin/plugins/${encodeURIComponent(id)}?review`;
}

/** Why no version works here. */
export function misfitText(misfit: BrowseMisfit, t: Translate): string {
  return misfit.kind === "corlith"
    ? t("browse-state-misfit-corlith", { needs: misfit.needs })
    : t("browse-state-misfit-interface", { needs: misfit.needs });
}
