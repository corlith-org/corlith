import { Link, router } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Time } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { useMessages, useT } from "../../../hooks/useMessages";
import { useZone } from "../../../hooks/useShared";
import { formatDateTime } from "../../../lib/format";
import { contentUrl } from "../../../lib/routes";
import type { ContentRevisionsProps, Revision, RevisionBy } from "../../../types/contract";

/** Every kind of maker, by its message. */
const KINDS: Record<RevisionBy["kind"], string> = {
  operator: "admin-content-by-operator",
  account: "admin-content-by-account",
  agent: "admin-content-by-agent",
  unattended: "admin-content-by-unattended",
  system: "admin-content-by-system",
  plugin: "admin-content-by-plugin",
  visitor: "admin-content-by-visitor",
  self_service: "admin-content-by-self-service",
};

/** How a revision was made, in words: who, through which front, with which tool and token. */
function MadeBy({ by }: { by: RevisionBy | null | undefined }) {
  const t = useT();
  if (by == null) {
    return <>{t("admin-content-by-unrecorded")}</>;
  }
  const parts = [by.agent != null ? t("admin-content-by-agent-named", { agent: by.agent }) : t(KINDS[by.kind])];
  if (by.front != null) parts.push(t("admin-content-by-front", { front: by.front }));
  if (by.tool != null) parts.push(t("admin-content-by-tool", { tool: by.tool }));
  if (by.token != null) parts.push(t("admin-content-by-token", { token: by.token }));
  return <>{parts.join(", ")}</>;
}

export default function ContentRevisions({ entity, revisions }: ContentRevisionsProps) {
  const t = useT();
  const { lang } = useMessages();
  const zone = useZone();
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
          { key: "by", header: t("admin-content-made-by"), render: (row) => <MadeBy by={row.by} /> },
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
                  ariaLabel={t("admin-content-revert-aria", { date: formatDateTime(row.created_at, lang, zone) })}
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
