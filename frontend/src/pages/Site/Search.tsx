import { Link } from "@inertiajs/react";
import { Breadcrumbs } from "../../components/Breadcrumbs";
import { ListingPager } from "../../components/ListingResults";
import { PageHead } from "../../components/PageHead";
import { SearchForm, Segments } from "../../components/SearchForm";
import { useT, type Translate } from "../../hooks/useMessages";
import type { SearchResult, SiteSearchProps } from "../../types/contract";

function Result({ result }: { result: SearchResult }) {
  const title = <Segments segments={result.title} />;
  return (
    <li className="search-result">
      <h2 className="search-result__title">{result.href === undefined ? title : <Link href={result.href}>{title}</Link>}</h2>
      {result.snippet.length > 0 && (
        <p className="search-result__snippet">
          <Segments segments={result.snippet} />
        </p>
      )}
    </li>
  );
}

/** What the live region says: the count, the wait, or nothing before a search. */
function status({ search, found }: SiteSearchProps, t: Translate): string {
  if (search.throttled !== null) {
    return t("site-search-throttled", { seconds: search.throttled });
  }
  if (found.terms.length === 0) {
    return "";
  }
  return found.total === 0 ? t("site-search-none") : t("ui-listing-count", { count: found.total });
}

/** The search page: the form, then the results the visitor may see, a page at a time. */
export default function SiteSearch(props: SiteSearchProps) {
  const t = useT();
  const { layout, search, found } = props;
  const title = search.query === "" ? t("common-search") : `${t("common-search")}: ${search.query}`;
  const announced = status(props, t);
  return (
    <article className="search">
      <PageHead layout={layout} fallback={{ title, description: "", ogTitle: title, ogType: "website" }} />
      <Breadcrumbs crumbs={layout?.breadcrumbs ?? []} />
      <header className="entity__header">
        <h1>{t("common-search")}</h1>
      </header>
      <SearchForm action={search.action} query={search.query} label={t("ui-search-again")} />
      <p className="search__status" role="status" aria-live="polite">
        {announced}
      </p>
      {search.throttled === null && found.terms.length === 0 && <p className="teaser__meta">{t("site-search-prompt")}</p>}
      {found.items.length > 0 && (
        <section aria-label={t("site-search-results")}>
          <ol className="search-results">
            {found.items.map((result) => (
              <Result key={result.id} result={result} />
            ))}
          </ol>
          {found.pages > 1 && (
            <ListingPager base={search.action} query={{ q: search.query }} page={found.page} pages={found.pages} total={null} more={found.more} />
          )}
        </section>
      )}
    </article>
  );
}
