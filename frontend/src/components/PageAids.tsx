/**
 * What helps with a long page: a line that fills as it is read, coming to rest at its boxes, and the
 * way back to its top, all the stylesheet's alone; and a list of its boxes, which comes with scripts.
 */
import { lazy, Suspense } from "react";
// Never inline, small as it is: the content security policy takes no sheet from a `data:` address.
import address from "../styles/aids.css?url&no-inline";
import { useT } from "../hooks/useMessages";
import type { PageFrame } from "../lib/theme";
import { useHydrated } from "./display";

const PageDots = lazy(() => import("./PageDots"));

export function PageAids({ readingBar, toTop, snaps = false, dots = false }: Pick<PageFrame, "readingBar" | "toTop"> & Partial<Pick<PageFrame, "snaps" | "dots">>) {
  const t = useT();
  const live = useHydrated();
  if (!readingBar && !snaps && !dots && toTop === undefined) {
    return null;
  }
  return (
    <>
      <link rel="stylesheet" href={address} precedence="parts" />
      {readingBar && <div className="reading-bar" aria-hidden="true" />}
      {snaps && <div className="page-snaps" hidden />}
      {dots && live && (
        <Suspense fallback={null}>
          <PageDots />
        </Suspense>
      )}
      {toTop !== undefined && (
        // The browser's own: `#top` is the top of the page, for the focus too. In a landmark, as everything on a page is.
        <nav aria-label={t("ui-shell-to-top")}>
          <a href="#top" className={`to-top to-top--${toTop}`} aria-label={toTop === "words" ? undefined : t("ui-shell-to-top")}>
            {toTop === "words" ? (
              t("ui-shell-to-top")
            ) : (
              <svg viewBox="0 0 48 48" aria-hidden="true" focusable="false">
                {toTop === "ring" && <circle cx="24" cy="24" r="22" pathLength={1} />}
                <path d="M24 33V15M16 23l8-8 8 8" />
              </svg>
            )}
          </a>
        </nav>
      )}
    </>
  );
}
