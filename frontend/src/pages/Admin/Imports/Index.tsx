import { Link } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { Badge, Notice, Time, type Tone } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { useT, type Translate } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import { importUrl } from "../../../lib/routes";
import type { ImportRun, ImportState, ImportsIndexProps } from "../../../types/contract";

const STATES: Record<ImportState, { label: string; tone: Tone }> = {
  running: { label: messageId("admin-imports-state-running"), tone: "info" },
  rolling_back: { label: messageId("admin-imports-state-rolling-back"), tone: "info" },
  interrupted: { label: messageId("admin-imports-state-interrupted"), tone: "warning" },
  stopped: { label: messageId("admin-imports-state-stopped"), tone: "danger" },
  limited: { label: messageId("admin-imports-state-limited"), tone: "warning" },
  completed: { label: messageId("admin-imports-state-completed"), tone: "success" },
  rolled_back: { label: messageId("admin-imports-state-rolled-back"), tone: "neutral" },
  partly_rolled_back: { label: messageId("admin-imports-state-partly-rolled-back"), tone: "warning" },
};

/** What is typed is the same in every language. */
const TRY_COMMAND = "corlith import run export.xml --dry-run";

/** The state of a run in words (the value itself when it is not one this build knows). */
export function ImportStateBadge({ state }: { state: string }) {
  const t = useT();
  const known = Object.hasOwn(STATES, state) ? STATES[state as ImportState] : null;
  return known === null ? <Badge>{state}</Badge> : <Badge tone={known.tone}>{t(known.label)}</Badge>;
}

/** What a run made and what it could not bring, of every kind of thing together. */
function summary(t: Translate, run: ImportRun): string {
  const counts = Object.values(run.counts);
  const sum = (of: "new" | "updated" | "not_imported") => counts.reduce((all, count) => all + count[of], 0);
  return t("admin-imports-summary", { new: sum("new"), updated: sum("updated"), missing: sum("not_imported") });
}

/** What was imported from other sites, newest first. An import begins on the command line only. */
export default function ImportsIndex({ runs }: ImportsIndexProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={t("admin-imports-title")} description={t("admin-imports-description")} />
      <Notice level="info">
        <p>{t("admin-imports-begin")}</p>
        <p>
          <code>{TRY_COMMAND}</code>
        </p>
      </Notice>
      <DataTable<ImportRun>
        caption={t("admin-imports-title")}
        rows={runs}
        rowKey={(row) => row.id}
        empty={t("admin-imports-empty")}
        columns={[
          {
            key: "file",
            header: t("admin-imports-file"),
            rowHeader: true,
            render: (row) => <Link href={importUrl(row.id)}>{row.file}</Link>,
          },
          { key: "site", header: t("admin-imports-site"), render: (row) => row.site },
          { key: "state", header: t("common-status"), render: (row) => <ImportStateBadge state={row.state} /> },
          { key: "counts", header: t("admin-imports-brought"), render: (row) => summary(t, row) },
          { key: "started", header: t("admin-imports-started"), render: (row) => <Time value={row.started_at} /> },
        ]}
      />
    </>
  );
}
