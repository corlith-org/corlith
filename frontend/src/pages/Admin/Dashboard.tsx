import { Link } from "@inertiajs/react";
import { DataTable } from "../../components/DataTable";
import { Notice, PublishedBadge, Time } from "../../components/display";
import { PageHeader } from "../../components/PageHeader";
import { useT } from "../../hooks/useMessages";
import { contentUrl } from "../../lib/routes";
import type { DashboardProps, EntitySummary } from "../../types/contract";

export default function Dashboard({ stats, recent, warnings }: DashboardProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={t("admin-dashboard-title")} />
      {warnings.length > 0 && (
        <Notice level="warning" title={t("admin-dashboard-warning")}>
          <ul>
            {warnings.map((warning) => (
              <li key={warning}>{warning}</li>
            ))}
          </ul>
        </Notice>
      )}
      <section aria-labelledby="stats-heading">
        <h2 id="stats-heading" className="visually-hidden">
          {t("admin-dashboard-glance")}
        </h2>
        <dl className="stats">
          <div className="stats__item">
            <dt>{t("admin-dashboard-content")}</dt>
            <dd>{stats.content}</dd>
          </div>
          <div className="stats__item">
            <dt>{t("admin-dashboard-users")}</dt>
            <dd>{stats.users}</dd>
          </div>
          <div className="stats__item">
            <dt>{t("admin-dashboard-plugins")}</dt>
            <dd>{stats.plugins}</dd>
          </div>
        </dl>
      </section>
      <section aria-labelledby="recent-heading">
        <h2 id="recent-heading">{t("admin-dashboard-recent")}</h2>
        <DataTable<EntitySummary>
          caption={t("admin-dashboard-recent-caption")}
          rows={recent}
          rowKey={(row) => row.id}
          empty={t("admin-dashboard-empty")}
          columns={[
            {
              key: "title",
              header: t("common-title"),
              rowHeader: true,
              render: (row) => <Link href={contentUrl(row.entity_type, row.id, "edit")}>{row.title}</Link>,
            },
            { key: "subtype", header: t("common-type"), render: (row) => row.subtype },
            { key: "status", header: t("common-status"), render: (row) => <PublishedBadge published={row.published} /> },
            { key: "updated", header: t("admin-dashboard-updated"), render: (row) => <Time value={row.updated_at} /> },
          ]}
        />
      </section>
    </>
  );
}
