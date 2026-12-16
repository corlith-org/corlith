import { Link } from "@inertiajs/react";
import { useT } from "../hooks/useMessages";
import type { Breadcrumb } from "../types/contract";

/** The trail from the home page to the page shown; nothing when there is only the page itself. */
export function Breadcrumbs({ crumbs }: { crumbs: readonly Breadcrumb[] }) {
  const t = useT();
  if (crumbs.length < 2) {
    return null;
  }
  return (
    <nav aria-label={t("ui-breadcrumb")} className="breadcrumbs">
      <ol className="breadcrumbs__list">
        {crumbs.map((crumb, index) => {
          const last = index === crumbs.length - 1;
          return (
            <li key={`${String(index)}-${crumb.title}`} className="breadcrumbs__item">
              {last || crumb.href === null ? (
                <span aria-current={last ? "page" : undefined}>{crumb.title}</span>
              ) : (
                <Link href={crumb.href}>{crumb.title}</Link>
              )}
            </li>
          );
        })}
      </ol>
    </nav>
  );
}
