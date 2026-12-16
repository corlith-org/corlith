import { Link } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { Badge, Time } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { StageName } from "../../../components/ReviewStages";
import { useT, type Translate } from "../../../hooks/useMessages";
import { moveText, OWN_WORK_ID } from "../../../lib/stages";
import type { QueueItem, StagesQueueProps } from "../../../types/contract";

/** User-visible text of the page, in one place. */
export const queueText = (t: Translate) => ({
  title: t("admin-stages-queue"),
  description: t("admin-stages-queue-description"),
  empty: t("admin-stages-queue-empty"),
  pending: t("admin-content-pending-version"),
  pendingHelp: t("admin-stages-pending-help"),
  translation: (langcode: string) => t("admin-stages-queue-translation", { langcode }),
  review: t("admin-stages-review"),
});

/** The review queue: items in a stage with a move the user may make. */
export default function StagesQueue({ items }: StagesQueueProps) {
  const t = useT();
  const QUEUE_TEXT = queueText(t);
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
            header: t("common-title"),
            rowHeader: true,
            render: (row) => (
              <>
                <Link href={row.edit_url}>{row.title}</Link>
                {row.translation_of !== null && <> {QUEUE_TEXT.translation(row.langcode)}</>}
              </>
            ),
          },
          { key: "subtype", header: t("admin-stages-content-type"), render: (row) => row.subtype },
          {
            key: "stage",
            header: t("admin-content-stage"),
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
          { key: "updated", header: t("admin-content-updated"), render: (row) => <Time value={row.updated_at} /> },
          {
            key: "moves",
            header: t("admin-stages-moves"),
            render: (row) => (
              <ul>
                {row.moves.map((move) => (
                  <li key={`${move.version}-${move.name}`}>
                    {moveText(move)}
                    {move.own_work && <> ({t(OWN_WORK_ID)})</>}
                  </li>
                ))}
              </ul>
            ),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (row) => (
              <Link href={row.edit_url} aria-label={t("admin-stages-review-aria", { title: row.title })}>
                {QUEUE_TEXT.review}
              </Link>
            ),
          },
        ]}
      />
    </>
  );
}
