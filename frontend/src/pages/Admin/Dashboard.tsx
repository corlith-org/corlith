import { Link } from "@inertiajs/react";
import { DataTable } from "../../components/DataTable";
import { Notice, PublishedBadge, Time } from "../../components/display";
import { PageHeader } from "../../components/PageHeader";
import { contentUrl } from "../../lib/routes";
import type { DashboardProps, EntitySummary } from "../../types/contract";

export default function Dashboard({ stats, recent, warnings }: DashboardProps) {
  return (
    <>
      <PageHeader title="Dashboard" />
      {warnings.length > 0 && (
        <Notice level="warning" title="Configuration warning">
          <ul>
            {warnings.map((warning) => (
              <li key={warning}>{warning}</li>
            ))}
          </ul>
        </Notice>
      )}
      <section aria-labelledby="stats-heading">
        <h2 id="stats-heading" className="visually-hidden">
          At a glance
        </h2>
        <dl className="stats">
          <div className="stats__item">
            <dt>Content items</dt>
            <dd>{stats.content}</dd>
          </div>
          <div className="stats__item">
            <dt>Users</dt>
            <dd>{stats.users}</dd>
          </div>
          <div className="stats__item">
            <dt>Plugins</dt>
            <dd>{stats.plugins}</dd>
          </div>
        </dl>
      </section>
      <section aria-labelledby="recent-heading">
        <h2 id="recent-heading">Recently updated</h2>
        <DataTable<EntitySummary>
          caption="Recently updated content"
          rows={recent}
          rowKey={(row) => row.id}
          empty="No content yet."
          columns={[
            {
              key: "title",
              header: "Title",
              rowHeader: true,
              render: (row) => <Link href={contentUrl(row.entity_type, row.id, "edit")}>{row.title}</Link>,
            },
            { key: "bundle", header: "Type", render: (row) => row.bundle },
            { key: "status", header: "Status", render: (row) => <PublishedBadge published={row.published} /> },
            { key: "updated", header: "Updated", render: (row) => <Time value={row.updated_at} /> },
          ]}
        />
      </section>
    </>
  );
}
