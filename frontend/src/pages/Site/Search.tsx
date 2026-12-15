import { Link } from "@inertiajs/react";
import { Breadcrumbs } from "../../components/Breadcrumbs";
import { ListingPager } from "../../components/ListingResults";
import { PageHead } from "../../components/PageHead";
import { SEARCH_TEXT, SearchForm, Segments } from "../../components/SearchForm";
import type { SearchResult, SiteSearchProps } from "../../types/contract";

/** User-visible text of the page, in one place. */
export const SITE_SEARCH_TEXT = {
  title: "Search",
  results: "Results",
  count: (total: number) => (total === 1 ? "1 result" : `${String(total)} results`),
  none: "Nothing was found. Try other or fewer words.",
  prompt: "Type one or more words of three letters or more; every word must be found.",
  throttled: (seconds: number) => `You searched very often. Please wait ${String(seconds)} seconds, then search again.`,
};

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
function status({ search, found }: SiteSearchProps): string {
  if (search.throttled !== null) {
    return SITE_SEARCH_TEXT.throttled(search.throttled);
  }
  if (found.terms.length === 0) {
    return "";
  }
  return found.total === 0 ? SITE_SEARCH_TEXT.none : SITE_SEARCH_TEXT.count(found.total);
}

/** The search page: the form, then the results the visitor may see, a page at a time. */
export default function SiteSearch(props: SiteSearchProps) {
  const { layout, search, found } = props;
  const title = search.query === "" ? SITE_SEARCH_TEXT.title : `${SITE_SEARCH_TEXT.title}: ${search.query}`;
  const announced = status(props);
  return (
    <article className="search">
      <PageHead layout={layout} fallback={{ title, description: "", ogTitle: title, ogType: "website" }} />
      <Breadcrumbs crumbs={layout?.breadcrumbs ?? []} />
      <header className="entity__header">
        <h1>{SITE_SEARCH_TEXT.title}</h1>
      </header>
      <SearchForm action={search.action} query={search.query} label={SEARCH_TEXT.again} />
      <p className="search__status" role="status" aria-live="polite">
        {announced}
      </p>
      {search.throttled === null && found.terms.length === 0 && <p className="teaser__meta">{SITE_SEARCH_TEXT.prompt}</p>}
      {found.items.length > 0 && (
        <section aria-label={SITE_SEARCH_TEXT.results}>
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
