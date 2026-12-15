import { Link } from "@inertiajs/react";
import { buildUrl, type QueryValue } from "../lib/url";

export interface PaginationProps {
  total: number;
  limit: number;
  offset: number;
  /** Path of the listing; `query` (the active filters) is preserved on every link. */
  path: string;
  query?: Record<string, QueryValue>;
}

/** Offset-based pagination links that keep the active filters. */
export function Pagination({ total, limit, offset, path, query = {} }: PaginationProps) {
  if (total === 0) {
    return null;
  }
  const size = limit > 0 ? limit : total;
  const page = Math.floor(offset / size) + 1;
  const pages = Math.max(1, Math.ceil(total / size));
  const first = Math.min(offset + 1, total);
  const last = Math.min(offset + size, total);
  const href = (target: number): string => buildUrl(path, { ...query, offset: target > 0 ? target : undefined });
  const previous = offset > 0 ? Math.max(0, offset - size) : null;
  const next = offset + size < total ? offset + size : null;
  return (
    <nav className="pagination" aria-label="Pagination">
      <p className="pagination__summary">
        Showing {first}–{last} of {total}
      </p>
      {pages > 1 && (
        <ul className="pagination__links">
          <li>
            {previous === null ? (
              <span className="btn btn--ghost" aria-disabled="true">
                Previous
              </span>
            ) : (
              <Link className="btn btn--ghost" href={href(previous)} rel="prev">
                Previous
              </Link>
            )}
          </li>
          <li aria-current="page" className="pagination__page">
            Page {page} of {pages}
          </li>
          <li>
            {next === null ? (
              <span className="btn btn--ghost" aria-disabled="true">
                Next
              </span>
            ) : (
              <Link className="btn btn--ghost" href={href(next)} rel="next">
                Next
              </Link>
            )}
          </li>
        </ul>
      )}
    </nav>
  );
}
