import { Link } from "@inertiajs/react";
import { PageHeader } from "../../../components/PageHeader";
import { TimeZoneForm } from "../../../components/TimeZoneForm";
import { useT } from "../../../hooks/useMessages";
import { useShared } from "../../../hooks/useShared";
import type { ScheduledProps } from "../../../types/contract";

/** The pending scheduled changes of the items the user may view, soonest first. */
export default function Scheduled({ items, time_zone, can_administer, settings_url }: ScheduledProps) {
  const t = useT();
  const { site } = useShared();
  return (
    <>
      <PageHeader title={t("admin-content-scheduled-title")} description={t("admin-content-scheduled-description", { zone: time_zone })} />
      {items.length === 0 ? (
        <p>{t("admin-content-scheduled-empty")}</p>
      ) : (
        <table className="table">
          <caption className="visually-hidden">{t("admin-content-scheduled-caption")}</caption>
          <thead>
            <tr>
              <th scope="col">{t("admin-content-scheduled-when", { zone: time_zone })}</th>
              <th scope="col">{t("admin-content-item")}</th>
              <th scope="col">{t("admin-content-scheduled-change")}</th>
              <th scope="col">{t("admin-content-scheduled-by")}</th>
            </tr>
          </thead>
          <tbody>
            {items.map((item) => (
              <tr key={item.id}>
                <td>
                  <time dateTime={item.run_at}>{item.local.replace("T", " ")}</time>
                </td>
                <td>
                  <Link href={item.edit_url}>{item.title}</Link>
                </td>
                <td>{item.action === "publish" ? t("admin-content-action-publish") : t("admin-content-action-unpublish")}</td>
                <td>{item.scheduled_by ?? "—"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {can_administer &&
        (settings_url === null ? (
          <TimeZoneForm chosen={site.time_zone ?? null} />
        ) : (
          <p>
            <Link href={settings_url}>{t("admin-content-zone-change")}</Link>
          </p>
        ))}
    </>
  );
}
