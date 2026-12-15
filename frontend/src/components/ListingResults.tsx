import { Link } from "@inertiajs/react";
import type { ReactNode } from "react";
import { buildUrl, type QueryValue } from "../lib/url";
import type { ListingDescription, RenderContext, RenderField, RenderTree } from "../types/contract";
import { RenderTreeView, RenderedNode } from "./RenderTree";

/** User-visible text of listings, in one place. */
export const LISTING_TEXT = {
  empty: "Nothing to show here yet.",
  title: "Title",
  previous: "Previous",
  first: "First page",
  next: "Next",
  pages: (page: number, pages: number) => `Page ${String(page)} of ${String(pages)}`,
  page: (page: number) => `Page ${String(page)}`,
  count: (total: number) => (total === 1 ? "1 result" : `${String(total)} results`),
  more: "More",
  feed: "Feed",
};

function own<T>(record: Readonly<Record<string, T>>, key: string): T | undefined {
  return Object.hasOwn(record, key) ? record[key] : undefined;
}

/** The field `name` of `tree`, wherever it is (top level or in a section). */
export function fieldOf(tree: RenderTree | undefined, name: string): RenderField | undefined {
  for (const item of tree?.items ?? []) {
    if (item.kind === "field" && item.field === name) {
      return item;
    }
    if (item.kind === "section") {
      const found = item.items.find((field) => field.field === name);
      if (found !== undefined) {
        return found;
      }
    }
  }
  return undefined;
}

function Values({ field, context }: { field: RenderField | undefined; context: RenderContext }) {
  if (field === undefined) {
    return null;
  }
  return (
    <>
      {field.values.map((node, index) => (
        // Values have no identity of their own: their position is it.
        <span key={index} className="listing__value">
          <RenderedNode node={node} context={context} />
        </span>
      ))}
    </>
  );
}

export interface ResultItem {
  id: string;
  title: string;
}

function Title({ item, urls }: { item: ResultItem; urls: Record<string, string> }) {
  const url = own(urls, item.id);
  return url === undefined ? <>{item.title}</> : <Link href={url}>{item.title}</Link>;
}

/**
 * A listing's results as it shows them: each item through its render tree (a presentation),
 * or a table or list of the chosen fields with the item's title linked. One component for the
 * listing's page and its pieces.
 */
export function ListingResults({
  listing,
  items,
  displays,
  context,
  level = 2,
}: {
  listing: ListingDescription;
  items: readonly ResultItem[];
  displays: Record<string, RenderTree>;
  context: RenderContext;
  /** The heading level of each item's title. */
  level?: 2 | 3;
}): ReactNode {
  if (items.length === 0) {
    return <p className="empty-state">{listing.empty_text === "" ? LISTING_TEXT.empty : listing.empty_text}</p>;
  }
  const Heading = level === 2 ? "h2" : "h3";
  const show = listing.show;
  if (show.style === "presentation") {
    return (
      <ul className="teasers">
        {items.map((item) => {
          const tree = own(displays, item.id);
          return (
            <li key={item.id}>
              <article className="teaser" aria-labelledby={`result-${listing.name}-${item.id}`}>
                <Heading id={`result-${listing.name}-${item.id}`}>
                  <Title item={item} urls={context.urls} />
                </Heading>
                {tree !== undefined && <RenderTreeView className="teaser__summary" tree={tree} context={context} />}
              </article>
            </li>
          );
        })}
      </ul>
    );
  }
  if (show.layout === "table") {
    return (
      <div className="table-wrap">
        <table className="table listing-table">
          <caption className="visually-hidden">{listing.title}</caption>
          <thead>
            <tr>
              <th scope="col">{LISTING_TEXT.title}</th>
              {show.fields.map((field) => (
                <th key={field.name} scope="col">
                  {field.label}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {items.map((item) => {
              const tree = own(displays, item.id);
              return (
                <tr key={item.id}>
                  <th scope="row">
                    <Title item={item} urls={context.urls} />
                  </th>
                  {show.fields.map((field) => (
                    <td key={field.name}>
                      <Values field={fieldOf(tree, field.name)} context={context} />
                    </td>
                  ))}
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    );
  }
  return (
    <ul className="listing-list">
      {items.map((item) => {
        const tree = own(displays, item.id);
        const shown = show.fields.flatMap((field) => {
          const found = fieldOf(tree, field.name);
          return found === undefined ? [] : [{ label: field.label, found }];
        });
        return (
          <li key={item.id}>
            <Heading>
              <Title item={item} urls={context.urls} />
            </Heading>
            {shown.length > 0 && (
              <dl className="listing-list__fields">
                {shown.map(({ label, found }) => (
                  <div key={found.field}>
                    <dt>{label}</dt>
                    <dd>
                      <Values field={found} context={context} />
                    </dd>
                  </div>
                ))}
              </dl>
            )}
          </li>
        );
      })}
    </ul>
  );
}

/** Previous and next links of a listing's pages, keeping what the visitor chose. */
export function ListingPager({
  base,
  query,
  page,
  pages,
  total,
  more,
  after = null,
}: {
  base: string;
  query: Record<string, QueryValue>;
  page: number;
  pages: number | null;
  total: number | null;
  more: boolean;
  /**
   * The next page's continuation, while access hooks decide: such pages are reached one after
   * the other (`after`), and the way back is the first page.
   */
  after?: string | null;
}) {
  const sealed = pages === null && after !== null;
  const href = (target: number) =>
    sealed && target > page ? buildUrl(base, { ...query, after }) : buildUrl(base, { ...query, page: target > 1 && !sealed ? target : undefined });
  const previous = page > 1 ? (sealed ? 1 : page - 1) : null;
  const next = more ? page + 1 : null;
  return (
    <nav className="pagination" aria-label="Pagination">
      {total !== null && <p className="pagination__summary">{LISTING_TEXT.count(total)}</p>}
      {(previous !== null || next !== null) && (
        <ul className="pagination__links">
          <li>
            {previous === null ? (
              <span className="btn btn--ghost" aria-disabled="true">
                {LISTING_TEXT.previous}
              </span>
            ) : (
              <Link className="btn btn--ghost" href={href(previous)} rel={sealed ? "first" : "prev"}>
                {sealed ? LISTING_TEXT.first : LISTING_TEXT.previous}
              </Link>
            )}
          </li>
          <li aria-current="page" className="pagination__page">
            {pages === null ? LISTING_TEXT.page(page) : LISTING_TEXT.pages(page, pages)}
          </li>
          <li>
            {next === null ? (
              <span className="btn btn--ghost" aria-disabled="true">
                {LISTING_TEXT.next}
              </span>
            ) : (
              <Link className="btn btn--ghost" href={href(next)} rel="next">
                {LISTING_TEXT.next}
              </Link>
            )}
          </li>
        </ul>
      )}
    </nav>
  );
}
