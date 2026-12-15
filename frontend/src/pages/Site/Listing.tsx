import { router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Breadcrumbs } from "../../components/Breadcrumbs";
import { Button } from "../../components/Button";
import { Field } from "../../components/Field";
import { Select, TextInput } from "../../components/inputs";
import { LISTING_TEXT, ListingPager, ListingResults } from "../../components/ListingResults";
import { PageHead } from "../../components/PageHead";
import type { ListingDescription, SiteListingProps } from "../../types/contract";

/** User-visible text of the page, in one place. */
export const SITE_LISTING_TEXT = {
  filters: (title: string) => `Filter ${title}`,
  sort: "Order",
  defaultSort: "Default",
  apply: "Show",
  any: "Any",
  yes: "Yes",
  no: "No",
  several: "Separate several values with commas.",
};

type Filter = ListingDescription["visitor_filters"][number];

/** One visitor filter's control, by how its value is entered. */
function FilterControl({ filter, value, onChange }: { filter: Filter; value: string; onChange: (value: string) => void }) {
  const id = `filter-${filter.key}`;
  return (
    <Field id={id} label={filter.label} description={filter.multiple ? SITE_LISTING_TEXT.several : undefined}>
      {(control) => {
        switch (filter.input) {
          case "choice":
            return (
              <Select
                {...control}
                value={value}
                placeholder={SITE_LISTING_TEXT.any}
                options={filter.choices.map((choice) => ({ value: choice.value, label: choice.label }))}
                onValueChange={onChange}
              />
            );
          case "boolean":
            return (
              <Select
                {...control}
                value={value}
                placeholder={SITE_LISTING_TEXT.any}
                options={[
                  { value: "true", label: SITE_LISTING_TEXT.yes },
                  { value: "false", label: SITE_LISTING_TEXT.no },
                ]}
                onValueChange={onChange}
              />
            );
          case "date":
            return (
              <input
                {...control}
                type="date"
                className="input"
                value={value}
                onChange={(event) => {
                  onChange(event.target.value);
                }}
              />
            );
          case "number":
            return <TextInput {...control} inputMode="decimal" value={value} onValueChange={onChange} />;
          default:
            return <TextInput {...control} type={filter.input === "text" ? "search" : "text"} value={value} onValueChange={onChange} />;
        }
      }}
    </Field>
  );
}

/** What a visitor may choose: the listing's filters and sort orders, applied with a visit. */
function Choices({ listing, base, chosen }: { listing: ListingDescription; base: string; chosen: SiteListingProps["chosen"] }) {
  const [filters, setFilters] = useState<Record<string, string>>(chosen.filters);
  const [sort, setSort] = useState(chosen.sort ?? "");
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    const query: Record<string, string> = {};
    for (const filter of listing.visitor_filters) {
      const value = (Object.hasOwn(filters, filter.key) ? filters[filter.key] : undefined)?.trim() ?? "";
      if (value !== "") {
        query[filter.key] = value;
      }
    }
    if (sort !== "") {
      query.sort = sort;
    }
    router.get(base, query, { preserveScroll: true });
  };
  return (
    <form className="filters" role="search" aria-label={SITE_LISTING_TEXT.filters(listing.title)} onSubmit={onSubmit}>
      {listing.visitor_filters.map((filter) => (
        <FilterControl
          key={filter.key}
          filter={filter}
          value={(Object.hasOwn(filters, filter.key) ? filters[filter.key] : undefined) ?? ""}
          onChange={(value) => {
            setFilters((current) => ({ ...current, [filter.key]: value }));
          }}
        />
      ))}
      {listing.visitor_sorts.length > 0 && (
        <Field id="listing-sort" label={SITE_LISTING_TEXT.sort}>
          {(control) => (
            <Select
              {...control}
              value={sort}
              placeholder={SITE_LISTING_TEXT.defaultSort}
              options={listing.visitor_sorts.map((choice) => ({ value: choice.key, label: choice.label }))}
              onValueChange={setSort}
            />
          )}
        </Field>
      )}
      <div className="filters__actions">
        <Button type="submit" variant="primary">
          {SITE_LISTING_TEXT.apply}
        </Button>
      </div>
    </form>
  );
}

/** A listing's page: its results as the visitor may see them, filters, order and pages. */
export default function SiteListing({ listing, parameter, chosen, results, displays, markup, media, urls, layout }: SiteListingProps) {
  const title = parameter?.kind === "term" ? `${listing.title}: ${parameter.title}` : listing.title;
  const base = `${listing.path ?? ""}${parameter === null ? "" : `/${parameter.id}`}`;
  const query = { ...chosen.filters, sort: chosen.sort ?? undefined };
  const hasChoices = listing.visitor_filters.length > 0 || listing.visitor_sorts.length > 0;
  return (
    <article className="listing">
      <PageHead layout={layout} fallback={{ title, description: listing.description, ogTitle: title, ogType: "website" }} />
      <Breadcrumbs crumbs={layout?.breadcrumbs ?? []} />
      <header className="entity__header">
        <h1>{title}</h1>
        {listing.description !== "" && <p className="teaser__meta">{listing.description}</p>}
      </header>
      {hasChoices && <Choices listing={listing} base={base} chosen={chosen} />}
      <ListingResults listing={listing} items={results.items} displays={displays} context={{ markup, media, urls }} />
      {listing.paging === "pages" && (
        <ListingPager base={base} query={query} page={results.page} pages={results.pages} total={results.total} more={results.more} after={results.next ?? null} />
      )}
      {listing.feed !== null && (
        <p className="listing__feed">
          <a href={listing.feed}>
            {LISTING_TEXT.feed}
          </a>
        </p>
      )}
    </article>
  );
}
