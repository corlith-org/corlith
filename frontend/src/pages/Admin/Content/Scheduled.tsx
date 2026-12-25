import { Link } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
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
      <DataTable
        caption={t("admin-content-scheduled-caption")}
        columns={[
          { key: "when", header: t("admin-content-scheduled-when", { zone: time_zone }), render: (item) => <time dateTime={item.run_at}>{item.local.replace("T", " ")}</time> },
          { key: "item", header: t("admin-content-item"), rowHeader: true, render: (item) => <Link href={item.edit_url}>{item.title}</Link> },
          { key: "change", header: t("admin-content-scheduled-change"), render: (item) => (item.action === "publish" ? t("admin-content-action-publish") : t("admin-content-action-unpublish")) },
          { key: "by", header: t("admin-content-scheduled-by"), render: (item) => item.scheduled_by ?? "—" },
        ]}
        rows={items}
        rowKey={(item) => item.id}
        empty={t("admin-content-scheduled-empty")}
      />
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
