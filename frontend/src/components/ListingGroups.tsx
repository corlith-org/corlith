import { Link } from "@inertiajs/react";
import { useMessages, useT } from "../hooks/useMessages";
import { messageId } from "../lib/messages";
import { buildUrl, type QueryValue } from "../lib/url";
import { writeNumber } from "../lib/written";
import type { JsonValue } from "../types/json";
import type { ListingDescription, ListingFigure, ListingGroup, ListingGroups as Groups } from "../types/contract";
import { Time } from "./display";
import { TableWrap } from "./TableWrap";

type Described = NonNullable<ListingDescription["groups"]>;

const FIGURES: Record<ListingFigure, string> = {
  count: messageId("ui-listing-group-count"),
  sum: messageId("ui-listing-group-sum"),
  average: messageId("ui-listing-group-average"),
  minimum: messageId("ui-listing-group-minimum"),
  maximum: messageId("ui-listing-group-maximum"),
};

/** The address that shows the items of a group, keeping what else the visitor chose. */
export function groupUrl(described: Described, value: string | null, base: string | null, query: Record<string, QueryValue>): string | null {
  if (value === null || described.link === null) {
    return null;
  }
  if (described.link.kind === "address") {
    return described.path === null ? null : buildUrl(`${described.path}/${encodeURIComponent(value)}`, query);
  }
  return base === null ? null : buildUrl(base, { ...query, [described.link.key]: value });
}

function Figure({ value, date }: { value: JsonValue; date: boolean }) {
  const { lang } = useMessages();
  if (typeof value === "number") {
    return <>{writeNumber(value, lang, { maximumFractionDigits: 2 })}</>;
  }
  return typeof value === "string" && date ? <Time value={value} style="date" /> : null;
}

function Name({ group }: { group: ListingGroup }) {
  const t = useT();
  const { lang } = useMessages();
  switch (typeof group.name) {
    case "string":
      return <>{group.name === "" ? t("ui-listing-group-none") : group.name}</>;
    case "number":
      return <>{writeNumber(group.name, lang)}</>;
    case "boolean":
      return <>{group.name ? t("common-yes") : t("common-no")}</>;
    default:
      return <>{t("ui-listing-group-none")}</>;
  }
}

/**
 * The groups a listing's items fall into, each with its figures and, where the visitor may choose
 * it, a link to its items. Figures the server withheld are left out whole, with the reason.
 */
export function ListingGroups({
  listing,
  groups,
  base,
  query = {},
  level = 2,
}: {
  listing: Pick<ListingDescription, "title" | "empty_text" | "groups">;
  groups: Groups;
  /** The address of the listing as it is shown now, without its query. */
  base: string | null;
  /** What the visitor chose. */
  query?: Record<string, QueryValue>;
  level?: 2 | 3;
}) {
  const t = useT();
  const described = listing.groups;
  if (described === undefined || described === null || groups.items.length === 0) {
    return <p className="empty-state">{listing.empty_text === "" ? t("ui-listing-empty") : listing.empty_text}</p>;
  }
  const totals = groups.withheld ? [] : described.totals.map((total) => ({ ...total, name: t(FIGURES[total.of], { field: total.label ?? "" }) }));
  const name = (group: ListingGroup) => {
    const url = groupUrl(described, group.value, base, query);
    return url === null ? (
      <Name group={group} />
    ) : (
      <Link href={url}>
        <Name group={group} />
      </Link>
    );
  };
  const notes = (
    <>
      {groups.withheld && <p>{t("ui-listing-groups-withheld")}</p>}
      {groups.more && <p>{t("ui-listing-groups-more")}</p>}
    </>
  );
  // Groups have no identity of their own: their position is it.
  if (described.layout === "table") {
    return (
      <>
        <TableWrap name={listing.title}>
          <table className="table listing-groups">
            <caption className="visually-hidden">{listing.title}</caption>
            <thead>
              <tr>
                <th scope="col">{described.label}</th>
                {totals.map((total, index) => (
                  <th key={index} scope="col">
                    {total.name}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {groups.items.map((group, index) => (
                <tr key={index}>
                  <th scope="row">{name(group)}</th>
                  {totals.map((total, at) => (
                    <td key={at}>
                      <Figure value={group.totals[at] ?? null} date={total.date} />
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </TableWrap>
        {notes}
      </>
    );
  }
  const Heading = level === 2 ? "h2" : "h3";
  return (
    <>
      <ul className="listing-list">
        {groups.items.map((group, index) => (
          <li key={index}>
            <Heading>{name(group)}</Heading>
            {totals.length > 0 && (
              <dl className="listing-list__fields">
                {totals.map((total, at) =>
                  (group.totals[at] ?? null) === null ? null : (
                    <div key={at}>
                      <dt>{total.name}</dt>
                      <dd>
                        <Figure value={group.totals[at] ?? null} date={total.date} />
                      </dd>
                    </div>
                  ),
                )}
              </dl>
            )}
          </li>
        ))}
      </ul>
      {notes}
    </>
  );
}
