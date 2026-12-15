import { Link, router } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { Problems } from "../../../components/ReviewStages";
import { useShared } from "../../../hooks/useShared";
import { NEW_STAGE_SET_URL, REVIEW_URL, stageSetUrl } from "../../../lib/routes";
import type { StageSet, StagesIndexProps } from "../../../types/contract";

/** User-visible text of the page, in one place. */
export const STAGES_TEXT = {
  title: "Review stages",
  description:
    "Stage sets: the stages items of a content type pass through before they are published, and the moves between them. Items in a live stage are published.",
  add: "New stage set",
  full: (max: number) => `A site has at most ${String(max)} stage sets.`,
  empty: "There are no stage sets yet: content is published with its Published checkbox.",
  queue: "Awaiting review",
  live: "Live",
  none: "None",
  moves: (count: number) => (count === 1 ? "1 move" : `${String(count)} moves`),
};

/** The site's stage sets. */
export default function StagesIndex({ sets, max_sets }: StagesIndexProps) {
  const { errors } = useShared();
  const full = sets.length >= max_sets;
  return (
    <>
      <PageHeader title={STAGES_TEXT.title} description={STAGES_TEXT.description} actions={<Link href={REVIEW_URL}>{STAGES_TEXT.queue}</Link>} />
      <Problems id="stage-set-problems" errors={errors} />
      {full ? (
        <p>{STAGES_TEXT.full(max_sets)}</p>
      ) : (
        <p>
          <Link className="btn btn--primary" href={NEW_STAGE_SET_URL}>
            {STAGES_TEXT.add}
          </Link>
        </p>
      )}
      <DataTable<StageSet>
        caption="Stage sets"
        rows={sets}
        rowKey={(row) => row.name}
        empty={STAGES_TEXT.empty}
        columns={[
          { key: "label", header: "Stage set", rowHeader: true, render: (row) => <Link href={stageSetUrl(row.name)}>{row.label}</Link> },
          { key: "name", header: "Machine name", render: (row) => <code>{row.name}</code> },
          {
            key: "stages",
            header: "Stages",
            render: (row) => (
              <ol>
                {row.stages.map((stage) => (
                  <li key={stage.name}>
                    {stage.label} {stage.live && <Badge tone="success">{STAGES_TEXT.live}</Badge>}
                  </li>
                ))}
              </ol>
            ),
          },
          { key: "bundles", header: "Content types", render: (row) => (row.bundles.length === 0 ? STAGES_TEXT.none : row.bundles.join(", ")) },
          { key: "moves", header: "Moves", render: (row) => STAGES_TEXT.moves(row.moves.length) },
          {
            key: "actions",
            header: <span className="visually-hidden">Actions</span>,
            className: "table__actions",
            render: (row) => (
              <ConfirmAction
                label="Delete"
                ariaLabel={`Delete the stage set ${row.label}`}
                title={`Delete the stage set ${row.label}?`}
                message="Its content types are then published with their Published checkbox again. Items keep whether they are published now."
                onConfirm={() => {
                  router.delete(stageSetUrl(row.name), { preserveScroll: true });
                }}
              />
            ),
          },
        ]}
      />
    </>
  );
}
