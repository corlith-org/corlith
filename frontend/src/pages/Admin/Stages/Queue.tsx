import { Link } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { Badge, Time } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { StageName } from "../../../components/ReviewStages";
import { moveText, OWN_WORK_TEXT } from "../../../lib/stages";
import type { QueueItem, StagesQueueProps } from "../../../types/contract";

/** User-visible text of the page, in one place. */
export const QUEUE_TEXT = {
  title: "Awaiting review",
  description: "Items waiting for a move you may make. Open an item to review it and make the move.",
  empty: "Nothing is awaiting review.",
  pending: "Pending version",
  pendingHelp: "The published version stays public while this one waits.",
  translation: (langcode: string) => `Translation (${langcode})`,
  review: "Review",
};

/** The review queue: items in a stage with a move the user may make. */
export default function StagesQueue({ items }: StagesQueueProps) {
  return (
    <>
      <PageHeader title={QUEUE_TEXT.title} description={QUEUE_TEXT.description} />
      <DataTable<QueueItem>
        caption={QUEUE_TEXT.title}
        rows={items}
        rowKey={(row) => `${row.id}-${row.langcode}`}
        empty={QUEUE_TEXT.empty}
        columns={[
          {
            key: "title",
            header: "Title",
            rowHeader: true,
            render: (row) => (
              <>
                <Link href={row.edit_url}>{row.title}</Link>
                {row.translation_of !== null && <> {QUEUE_TEXT.translation(row.langcode)}</>}
              </>
            ),
          },
          { key: "bundle", header: "Content type", render: (row) => row.bundle },
          {
            key: "stage",
            header: "Stage",
            render: (row) => (
              <>
                <StageName stage={row.stage} />
                {row.pending && (
                  <>
                    {" "}
                    <Badge tone="info">{QUEUE_TEXT.pending}</Badge>
                    <span className="visually-hidden"> {QUEUE_TEXT.pendingHelp}</span>
                  </>
                )}
              </>
            ),
          },
          { key: "updated", header: "Updated", render: (row) => <Time value={row.updated_at} /> },
          {
            key: "moves",
            header: "Moves",
            render: (row) => (
              <ul>
                {row.moves.map((move) => (
                  <li key={`${move.version}-${move.name}`}>
                    {moveText(move)}
                    {move.own_work && <> ({OWN_WORK_TEXT})</>}
                  </li>
                ))}
              </ul>
            ),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">Actions</span>,
            className: "table__actions",
            render: (row) => (
              <Link href={row.edit_url} aria-label={`Review ${row.title}`}>
                {QUEUE_TEXT.review}
              </Link>
            ),
          },
        ]}
      />
    </>
  );
}
