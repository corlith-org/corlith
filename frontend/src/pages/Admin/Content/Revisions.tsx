import { Link, router } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Time } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { useMessages, useT } from "../../../hooks/useMessages";
import { formatDateTime } from "../../../lib/format";
import { contentUrl } from "../../../lib/routes";
import type { ContentRevisionsProps, Revision } from "../../../types/contract";

export default function ContentRevisions({ entity, revisions }: ContentRevisionsProps) {
  const t = useT();
  const { lang } = useMessages();
  return (
    <>
      <PageHeader
        title={t("admin-content-revisions-title", { title: entity.title })}
        actions={<Link href={contentUrl(entity.entity_type, entity.id, "edit")}>{t("common-edit")}</Link>}
      />
      <DataTable<Revision>
        caption={t("admin-content-revisions-caption")}
        rows={revisions}
        rowKey={(row) => row.id}
        empty={t("admin-content-revisions-empty")}
        columns={[
          { key: "created", header: t("admin-content-saved"), rowHeader: true, render: (row) => <Time value={row.created_at} /> },
          { key: "title", header: t("common-title"), render: (row) => row.title },
          { key: "author", header: t("admin-content-author"), render: (row) => row.author ?? "—" },
          ...(revisions.some((row) => row.stage != null || row.pending === true)
            ? [
                {
                  key: "stage",
                  header: t("admin-content-stage"),
                  render: (row: Revision) => (
                    <>
                      {row.stage ?? "—"} {row.pending === true && <Badge tone="info">{t("admin-content-pending-version")}</Badge>}
                    </>
                  ),
                },
              ]
            : []),
          { key: "message", header: t("admin-content-log-message"), render: (row) => row.message || "—" },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (row) =>
              row.current ? (
                <Badge tone="success">{t("admin-content-current")}</Badge>
              ) : (
                <ConfirmAction
                  label={t("admin-content-revert")}
                  ariaLabel={t("admin-content-revert-aria", { date: formatDateTime(row.created_at, lang) })}
                  variant="secondary"
                  title={t("admin-content-revert-title")}
                  message={t("admin-content-revert-message")}
                  onConfirm={() => {
                    router.post(contentUrl(entity.entity_type, entity.id, "revisions", row.id, "revert"));
                  }}
                />
              ),
          },
        ]}
      />
    </>
  );
}
