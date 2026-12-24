import { Link, router } from "@inertiajs/react";
import { useState } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Notice, Time } from "../../../components/display";
import { Field } from "../../../components/Field";
import { Select } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useT, type Translate } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import { IMPORTS_URL, importRollbackUrl, importUrl } from "../../../lib/routes";
import { goOnAfterStepUp } from "../../../lib/stepUp";
import { buildUrl } from "../../../lib/url";
import type { ImportCount, ImportMessage, ImportShowProps } from "../../../types/contract";
import { ImportStateBadge } from "./Index";

const LEVELS: Record<string, string> = {
  not_imported: messageId("admin-imports-level-not-imported"),
  changed: messageId("admin-imports-level-changed"),
  note: messageId("admin-imports-level-note"),
  kept: messageId("admin-imports-level-kept"),
};

function levelLabel(t: Translate, level: string): string {
  const id = LEVELS[level];
  return id === undefined ? level : t(id);
}

const COUNTED: { key: keyof ImportCount; label: string }[] = [
  { key: "found", label: messageId("admin-imports-count-found") },
  { key: "new", label: messageId("admin-imports-count-new") },
  { key: "updated", label: messageId("admin-imports-count-updated") },
  { key: "unchanged", label: messageId("admin-imports-count-unchanged") },
  { key: "used", label: messageId("admin-imports-count-used") },
  { key: "kept", label: messageId("admin-imports-count-kept") },
  { key: "not_imported", label: messageId("admin-imports-count-not-imported") },
];

/** What is typed is the same in every language. */
const tryCommand = (id: string): string => `corlith import rollback --run ${id} --dry-run`;

/** One import: how it stands, what it counted, what it said of single things, and its rollback. */
export default function ImportShow({ run, messages, filters, levels, first, next }: ImportShowProps) {
  const t = useT();
  const [level, setLevel] = useState(filters.level);
  const url = importUrl(run.id);
  const rollBack = () => {
    // Refused until the account has confirmed itself: made again once it has.
    router.post(
      importRollbackUrl(run.id),
      {},
      {
        preserveScroll: true,
        onError: (errors) => {
          if (errors.step_up !== undefined) {
            goOnAfterStepUp(rollBack);
          }
        },
      },
    );
  };
  const counts = Object.entries(run.counts);
  return (
    <>
      <PageHeader title={t("admin-imports-show-title", { file: run.file })} />
      <p>
        <Link href={IMPORTS_URL}>{t("admin-imports-all")}</Link>
      </p>
      <dl className="details">
        <dt>{t("common-status")}</dt>
        <dd>
          <ImportStateBadge state={run.state} />
        </dd>
        <dt>{t("admin-imports-site")}</dt>
        <dd>{run.site}</dd>
        <dt>{t("admin-imports-started")}</dt>
        <dd>
          <Time value={run.started_at} />
        </dd>
        <dt>{t("admin-imports-updated")}</dt>
        <dd>
          <Time value={run.updated_at} />
        </dd>
        <dt>{t("admin-imports-id")}</dt>
        <dd>
          <code>{run.id}</code>
        </dd>
      </dl>
      {run.works && (
        <Notice level="info">
          <p>{t("admin-imports-works")}</p>
          <Button
            onClick={() => {
              router.reload();
            }}
          >
            {t("admin-imports-refresh")}
          </Button>
        </Notice>
      )}
      {run.state === "interrupted" && (
        <Notice level="warning">
          <p>{t("admin-imports-interrupted")}</p>
        </Notice>
      )}
      <h2>{t("admin-imports-counts")}</h2>
      <DataTable<[string, ImportCount]>
        caption={t("admin-imports-counts")}
        rows={counts}
        rowKey={([what]) => what}
        empty={t("admin-imports-no-counts")}
        columns={[
          { key: "what", header: t("admin-imports-what"), rowHeader: true, render: ([what]) => what },
          ...COUNTED.map(({ key, label }) => ({ key, header: t(label), render: ([, count]: [string, ImportCount]) => count[key] })),
        ]}
      />
      <h2>{t("admin-imports-messages")}</h2>
      <form
        className="filters"
        role="search"
        aria-label={t("admin-imports-filter-label")}
        onSubmit={(event) => {
          event.preventDefault();
          router.get(buildUrl(url, { level }), {}, { preserveState: true });
        }}
      >
        <Field id="imports-level" label={t("admin-imports-level")}>
          {(control) => (
            <Select
              {...control}
              value={level}
              placeholder={t("admin-imports-any-level")}
              options={levels.map((value) => ({ value, label: levelLabel(t, value) }))}
              onValueChange={setLevel}
            />
          )}
        </Field>
        <div className="filters__actions">
          <Button type="submit">{t("common-filter")}</Button>
        </div>
      </form>
      <DataTable<ImportMessage>
        caption={t("admin-imports-messages")}
        rows={messages}
        rowKey={(row) => row.id}
        empty={t("admin-imports-no-messages")}
        columns={[
          {
            key: "of",
            header: t("admin-imports-of"),
            rowHeader: true,
            render: (row) => (row.foreign_id === "" ? t("admin-imports-whole-file") : `${row.kind} ${row.foreign_id} ${row.title}`.trim()),
          },
          { key: "level", header: t("admin-imports-level"), render: (row) => levelLabel(t, row.level) },
          { key: "message", header: t("admin-imports-message"), render: (row) => row.message },
        ]}
      />
      {(!first || next !== null) && (
        <nav className="pagination" aria-label={t("admin-imports-pages")}>
          {!first && <Link href={buildUrl(url, { level: filters.level })}>{t("admin-imports-first")}</Link>}
          {next !== null && <Link href={buildUrl(url, { level: filters.level, after: next })}>{t("admin-imports-next")}</Link>}
        </nav>
      )}
      {!run.works && run.state !== "rolled_back" && (
        <section aria-labelledby="imports-rollback">
          <h2 id="imports-rollback">{t("admin-imports-rollback-heading")}</h2>
          <p>{t("admin-imports-rollback-about")}</p>
          <p>
            <code>{tryCommand(run.id)}</code>
          </p>
          <ConfirmAction
            label={t("admin-imports-rollback")}
            title={t("admin-imports-rollback-title", { file: run.file })}
            message={t("admin-imports-rollback-message")}
            onConfirm={rollBack}
          />
        </section>
      )}
    </>
  );
}
