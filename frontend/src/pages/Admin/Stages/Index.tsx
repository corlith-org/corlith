import { Link, router } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { Problems } from "../../../components/ReviewStages";
import { useT, type Translate } from "../../../hooks/useMessages";
import { useShared } from "../../../hooks/useShared";
import { NEW_STAGE_SET_URL, REVIEW_URL, stageSetUrl } from "../../../lib/routes";
import type { StageSet, StagesIndexProps } from "../../../types/contract";

/** User-visible text of the page, in one place. */
export const stagesText = (t: Translate) => ({
  title: t("admin-stages-title"),
  description: t("admin-stages-description"),
  add: t("admin-stages-add"),
  full: (max: number) => t("admin-stages-full", { max }),
  empty: t("admin-stages-empty"),
  queue: t("admin-stages-queue"),
  live: t("admin-stages-live"),
  none: t("common-none"),
  moves: (count: number) => t("admin-stages-move-count", { count }),
});

/** The site's stage sets. */
export default function StagesIndex({ sets, max_sets }: StagesIndexProps) {
  const t = useT();
  const STAGES_TEXT = stagesText(t);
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
        caption={t("admin-stages-sets")}
        rows={sets}
        rowKey={(row) => row.name}
        empty={STAGES_TEXT.empty}
        columns={[
          { key: "label", header: t("admin-stages-set"), rowHeader: true, render: (row) => <Link href={stageSetUrl(row.name)}>{row.label}</Link> },
          { key: "name", header: t("admin-stages-name"), render: (row) => <code>{row.name}</code> },
          {
            key: "stages",
            header: t("admin-stages-stages"),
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
          { key: "subtypes", header: t("admin-stages-subtypes"), render: (row) => (row.subtypes.length === 0 ? STAGES_TEXT.none : row.subtypes.join(", ")) },
          { key: "moves", header: t("admin-stages-moves"), render: (row) => STAGES_TEXT.moves(row.moves.length) },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (row) => (
              <ConfirmAction
                label={t("common-delete")}
                ariaLabel={t("admin-stages-delete-aria", { label: row.label })}
                title={t("admin-stages-delete-title", { label: row.label })}
                message={t("admin-stages-delete-message")}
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
