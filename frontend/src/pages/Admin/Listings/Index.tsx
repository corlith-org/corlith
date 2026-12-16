import { Link, router } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { useT } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import { NEW_LISTING_URL, listingUrl } from "../../../lib/routes";
import type { ListingRow, ListingsIndexProps } from "../../../types/contract";

/** User-visible text of the page, in one place. */
export const LISTINGS_TEXT = {
  title: messageId("admin-listings-title"),
  description: messageId("admin-listings-description"),
  add: messageId("admin-listings-add"),
  empty: messageId("admin-listings-empty"),
  noPage: messageId("admin-listings-no-page"),
};

/** The site's listings. */
export default function ListingsIndex({ listings, max_listings }: ListingsIndexProps) {
  const t = useT();
  const full = listings.length >= max_listings;
  return (
    <>
      <PageHeader title={t(LISTINGS_TEXT.title)} description={t(LISTINGS_TEXT.description)} />
      {full ? (
        <p>{t("admin-listings-full", { max: max_listings })}</p>
      ) : (
        <p>
          <Link className="btn btn--primary" href={NEW_LISTING_URL}>
            {t(LISTINGS_TEXT.add)}
          </Link>
        </p>
      )}
      <DataTable<ListingRow>
        caption={t(LISTINGS_TEXT.title)}
        rows={listings}
        rowKey={(row) => row.name}
        empty={t(LISTINGS_TEXT.empty)}
        columns={[
          { key: "label", header: t("admin-listings-listing"), rowHeader: true, render: (row) => <Link href={listingUrl(row.name)}>{row.label}</Link> },
          { key: "name", header: t("admin-listings-machine-name"), render: (row) => <code>{row.name}</code> },
          { key: "subtypes", header: t("admin-listings-content-types"), render: (row) => `${row.entity_type}: ${row.subtypes.join(", ")}` },
          {
            key: "path",
            header: t("admin-listings-page"),
            render: (row) =>
              row.path === null ? (
                t(LISTINGS_TEXT.noPage)
              ) : (
                <>
                  <code>{row.path}</code> {row.feed !== "none" && <Badge tone="info">{row.feed === "atom" ? t("admin-listings-feed-atom") : t("admin-listings-feed-rss")}</Badge>}
                </>
              ),
          },
          { key: "api", header: t("admin-listings-api"), render: (row) => (row.api ? t("common-yes") : t("common-no")) },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (row) => (
              <ConfirmAction
                label={t("common-delete")}
                ariaLabel={t("admin-listings-delete", { label: row.label })}
                title={t("admin-listings-delete-title", { label: row.label })}
                message={t("admin-listings-delete-message")}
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
