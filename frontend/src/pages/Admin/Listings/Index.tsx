import { Link, router } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { NEW_LISTING_URL, listingUrl } from "../../../lib/routes";
import type { ListingRow, ListingsIndexProps } from "../../../types/contract";

/** User-visible text of the page, in one place. */
export const LISTINGS_TEXT = {
  title: "Listings",
  description:
    "Saved queries over content, each with its own page, feed, pieces and web API reads. Every visitor sees only the items they may view.",
  add: "New listing",
  full: (max: number) => `A site has at most ${String(max)} listings.`,
  empty: "There are no listings yet.",
  noPage: "No page",
};

/** The site's listings. */
export default function ListingsIndex({ listings, max_listings }: ListingsIndexProps) {
  const full = listings.length >= max_listings;
  return (
    <>
      <PageHeader title={LISTINGS_TEXT.title} description={LISTINGS_TEXT.description} />
      {full ? (
        <p>{LISTINGS_TEXT.full(max_listings)}</p>
      ) : (
        <p>
          <Link className="btn btn--primary" href={NEW_LISTING_URL}>
            {LISTINGS_TEXT.add}
          </Link>
        </p>
      )}
      <DataTable<ListingRow>
        caption={LISTINGS_TEXT.title}
        rows={listings}
        rowKey={(row) => row.name}
        empty={LISTINGS_TEXT.empty}
        columns={[
          { key: "label", header: "Listing", rowHeader: true, render: (row) => <Link href={listingUrl(row.name)}>{row.label}</Link> },
          { key: "name", header: "Machine name", render: (row) => <code>{row.name}</code> },
          { key: "bundles", header: "Content types", render: (row) => `${row.entity_type}: ${row.bundles.join(", ")}` },
          {
            key: "path",
            header: "Page",
            render: (row) =>
              row.path === null ? (
                LISTINGS_TEXT.noPage
              ) : (
                <>
                  <code>{row.path}</code> {row.feed !== "none" && <Badge tone="info">{row.feed === "atom" ? "Atom" : "RSS"}</Badge>}
                </>
              ),
          },
          { key: "api", header: "Web API", render: (row) => (row.api ? "Yes" : "No") },
          {
            key: "actions",
            header: <span className="visually-hidden">Actions</span>,
            className: "table__actions",
            render: (row) => (
              <ConfirmAction
                label="Delete"
                ariaLabel={`Delete the listing ${row.label}`}
                title={`Delete the listing ${row.label}?`}
                message="Its page, feed and pieces stop showing anything. Placements naming it leave it out."
                onConfirm={() => {
                  router.delete(listingUrl(row.name), { preserveScroll: true });
                }}
              />
            ),
          },
        ]}
      />
    </>
  );
}
