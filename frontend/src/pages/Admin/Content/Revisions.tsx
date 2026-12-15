import { Link, router } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Time } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { formatDateTime } from "../../../lib/format";
import { contentUrl } from "../../../lib/routes";
import type { ContentRevisionsProps, Revision } from "../../../types/contract";

export default function ContentRevisions({ entity, revisions }: ContentRevisionsProps) {
  return (
    <>
      <PageHeader
        title={`Revisions of ${entity.title}`}
        actions={<Link href={contentUrl(entity.entity_type, entity.id, "edit")}>Edit</Link>}
      />
      <DataTable<Revision>
        caption="Revisions, newest first"
        rows={revisions}
        rowKey={(row) => row.id}
        empty="No revisions."
        columns={[
          { key: "created", header: "Saved", rowHeader: true, render: (row) => <Time value={row.created_at} /> },
          { key: "title", header: "Title", render: (row) => row.title },
          { key: "author", header: "Author", render: (row) => row.author ?? "—" },
          ...(revisions.some((row) => row.stage != null || row.pending === true)
            ? [
                {
                  key: "stage",
                  header: "Stage",
                  render: (row: Revision) => (
                    <>
                      {row.stage ?? "—"} {row.pending === true && <Badge tone="info">Pending version</Badge>}
                    </>
                  ),
                },
              ]
            : []),
          { key: "message", header: "Log message", render: (row) => row.message || "—" },
          {
            key: "actions",
            header: <span className="visually-hidden">Actions</span>,
            className: "table__actions",
            render: (row) =>
              row.current ? (
                <Badge tone="success">Current</Badge>
              ) : (
                <ConfirmAction
                  label="Revert"
                  ariaLabel={`Revert to the revision saved ${formatDateTime(row.created_at)}`}
                  variant="secondary"
                  title="Revert to this revision?"
                  message="A new revision will be created with the content of this one. Later revisions are kept."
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
