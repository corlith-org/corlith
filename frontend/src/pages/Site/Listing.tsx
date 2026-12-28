import { router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Breadcrumbs } from "../../components/Breadcrumbs";
import { Button } from "../../components/Button";
import { Field } from "../../components/Field";
import { Select, TextInput } from "../../components/inputs";
import { ListingPager, ListingResults } from "../../components/ListingResults";
import { late } from "../../components/parts/basic/late";
import { PageHead } from "../../components/PageHead";
import { useT } from "../../hooks/useMessages";
import type { ListingDescription, SiteListingProps } from "../../types/contract";

type Filter = ListingDescription["visitor_filters"][number];

/** One visitor filter's control, by how its value is entered. */
function FilterControl({ filter, value, onChange }: { filter: Filter; value: string; onChange: (value: string) => void }) {
  const t = useT();
  const id = `filter-${filter.key}`;
  return (
    <Field id={id} label={filter.label} description={filter.multiple ? t("site-listing-several") : undefined}>
      {(control) => {
        switch (filter.input) {
          case "choice":
            return (
              <Select
                {...control}
                value={value}
                placeholder={t("site-listing-any")}
                options={filter.choices.map((choice) => ({ value: choice.value, label: choice.label }))}
                onValueChange={onChange}
              />
            );
          case "boolean":
            return (
              <Select
                {...control}
                value={value}
                placeholder={t("site-listing-any")}
                options={[
                  { value: "true", label: t("common-yes") },
                  { value: "false", label: t("common-no") },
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
  const t = useT();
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
    <form className="filters" role="search" aria-label={t("site-listing-filter", { title: listing.title })} onSubmit={onSubmit}>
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
        <Field id="listing-sort" label={t("site-listing-order")}>
          {(control) => (
            <Select
              {...control}
              value={sort}
              placeholder={t("site-listing-default")}
              options={listing.visitor_sorts.map((choice) => ({ value: choice.key, label: choice.label }))}
              onValueChange={setSort}
            />
          )}
        </Field>
      )}
      <div className="filters__actions">
        <Button type="submit" variant="primary">
          {t("common-show")}
        </Button>
      </div>
    </form>
  );
}

/** A listing's page: its results as the visitor may see them, filters, order and pages. */
export default function SiteListing({ listing, parameter, chosen, results, displays, markup, media, urls, layout, home = false }: SiteListingProps & { home?: boolean }) {
  const t = useT();
  const title = parameter?.kind === "term" ? `${listing.title}: ${parameter.title}` : listing.title;
  const base = `${listing.path ?? ""}${parameter === null ? "" : `/${parameter.id}`}`;
  const query = { ...chosen.filters, sort: chosen.sort ?? undefined };
  const groups = results.groups ?? null;
  // Fetched before a page with groups is drawn (`partsOf`).
  const Groups = late.groups?.ListingGroups;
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
      {groups === null ? (
        <ListingResults listing={listing} items={results.items} displays={displays} context={{ markup, media, urls }} />
      ) : (
        Groups && <Groups listing={listing} groups={groups} base={base} query={query} />
      )}
      {listing.paging === "pages" && groups === null && (
        <ListingPager base={base} query={query} page={results.page} pages={results.pages} total={home ? null : results.total} more={results.more} after={results.next ?? null} />
      )}
      {listing.feed !== null && (
        <p className="listing__feed">
          <a href={listing.feed}>
            {t("ui-listing-feed")}
          </a>
        </p>
      )}
    </article>
  );
}
