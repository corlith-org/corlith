import { Link, router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Time, type Tone } from "../../../components/display";
import { Field } from "../../../components/Field";
import { NumberInput, Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { Pagination } from "../../../components/Pagination";
import { useT } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import { JOBS_PURGE_URL, JOBS_URL, jobUrl } from "../../../lib/routes";
import { buildUrl } from "../../../lib/url";
import type { JobRow, JobState, JobsIndexProps, ScheduleRow } from "../../../types/contract";
import { TableWrap } from "../../../components/TableWrap";

const TONES: Record<JobState, Tone> = {
  pending: "info",
  running: "info",
  succeeded: "success",
  dead: "danger",
  cancelled: "neutral",
};

const STATE_LABELS: Record<JobState, string> = {
  pending: messageId("admin-jobs-state-pending"),
  running: messageId("admin-jobs-state-running"),
  succeeded: messageId("admin-jobs-state-succeeded"),
  dead: messageId("admin-jobs-state-dead"),
  cancelled: messageId("admin-jobs-state-cancelled"),
};

const FINISHED: JobState[] = ["succeeded", "dead", "cancelled"];

/** Counts of the jobs in each queue, by state. */
function Counts({ counts, queues, states }: Pick<JobsIndexProps, "counts" | "queues" | "states">) {
  const t = useT();
  const count = (queue: string, state: JobState) =>
    counts.find((row) => row.queue === queue && row.state === state)?.count ?? 0;
  return (
    <TableWrap name={t("admin-jobs-counts-caption")}>
      <table className="table">
        <caption className="visually-hidden">{t("admin-jobs-counts-caption")}</caption>
        <thead>
          <tr>
            <th scope="col">{t("admin-jobs-queue")}</th>
            {states.map((state) => (
              <th key={state} scope="col">
                {t(STATE_LABELS[state])}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {queues.map((queue) => (
            <tr key={queue}>
              <th scope="row">{queue}</th>
              {states.map((state) => (
                <td key={state}>{count(queue, state)}</td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </TableWrap>
  );
}

/** Delete finished jobs in one state older than some hours. */
function PurgeForm({ queues }: { queues: string[] }) {
  const t = useT();
  const [state, setState] = useState("succeeded");
  const [hours, setHours] = useState<number | null>(24);
  const [queue, setQueue] = useState("");
  const stateName = t(STATE_LABELS[state as JobState]);
  return (
    <form
      className="filters"
      aria-label={t("admin-jobs-purge-heading")}
      onSubmit={(event) => {
        event.preventDefault();
      }}
    >
      <Field id="purge-state" label={t("common-delete")}>
        {(control) => (
          <Select
            {...control}
            value={state}
            onValueChange={setState}
            options={FINISHED.map((value) => ({ value, label: t("admin-jobs-purge-option", { state: t(STATE_LABELS[value]) }) }))}
          />
        )}
      </Field>
      <Field id="purge-hours" label={t("admin-jobs-purge-hours")}>
        {(control) => <NumberInput {...control} integer value={hours} onValueChange={setHours} />}
      </Field>
      <Field id="purge-queue" label={t("admin-jobs-purge-queue")}>
        {(control) => (
          <Select
            {...control}
            value={queue}
            onValueChange={setQueue}
            placeholder={t("admin-jobs-every-queue")}
            options={queues.map((value) => ({ value, label: value }))}
          />
        )}
      </Field>
      <div className="filters__actions">
        <ConfirmAction
          label={t("admin-jobs-purge-button")}
          ariaLabel={t("admin-jobs-purge-label")}
          title={t("admin-jobs-purge-title", { state: stateName })}
          message={
            queue === ""
              ? t("admin-jobs-purge-message", { state: stateName, hours: hours ?? 0 })
              : t("admin-jobs-purge-message-queue", { state: stateName, queue, hours: hours ?? 0 })
          }
          onConfirm={() => {
            router.post(JOBS_PURGE_URL, { state, older_than_hours: hours ?? 0, queue }, { preserveScroll: true });
          }}
        />
      </div>
    </form>
  );
}

/** A plugin's schedule says whose it is; the name of its row says that only to those who know. */
function ScheduleName({ row }: { row: ScheduleRow }) {
  const t = useT();
  if (row.package === null) {
    return <code>{row.name}</code>;
  }
  return (
    <>
      <code>{row.name.slice(row.name.indexOf("/") + 1)}</code> <Badge tone="info">{t("admin-jobs-package", { package: row.package })}</Badge>
    </>
  );
}

function Schedules({ schedules }: { schedules: ScheduleRow[] }) {
  const t = useT();
  return (
    <DataTable<ScheduleRow>
      caption={t("admin-jobs-schedules")}
      rows={schedules}
      rowKey={(row) => row.name}
      empty={t("admin-jobs-no-schedules")}
      columns={[
        { key: "name", header: t("admin-jobs-schedule"), rowHeader: true, render: (row) => <ScheduleName row={row} /> },
        { key: "spec", header: t("admin-jobs-timing"), render: (row) => (row.spec === "" ? "—" : <code>{row.spec}</code>) },
        { key: "next", header: t("admin-jobs-next-run"), render: (row) => (row.next_at === null ? "—" : <Time value={row.next_at} />) },
        {
          key: "last",
          header: t("admin-jobs-last-run"),
          render: (row) => (row.last_fired_at === null ? t("admin-jobs-never") : <Time value={row.last_fired_at} />),
        },
        {
          key: "registered",
          header: t("common-status"),
          render: (row) =>
            row.registered ? <Badge tone="success">{t("admin-jobs-active")}</Badge> : <Badge tone="warning">{t("admin-jobs-not-registered")}</Badge>,
        },
      ]}
    />
  );
}

/** The background job queue: counts, the list (summaries only), schedules and actions. */
export default function JobsIndex({ counts, queues, states, jobs, filters, schedules, metrics }: JobsIndexProps) {
  const t = useT();
  const [state, setState] = useState(filters.state);
  const [queue, setQueue] = useState(filters.queue);
  const [type, setType] = useState(filters.type);
  const filtered = filters.state !== "" || filters.queue !== "" || filters.type !== "";
  const onFilter = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    router.get(buildUrl(JOBS_URL, { state, queue, type }), {}, { preserveState: true });
  };
  return (
    <>
      <PageHeader
        title={t("admin-jobs-title")}
        description={t("admin-jobs-metrics", {
          succeeded: metrics.succeeded,
          retried: metrics.retried,
          dead: metrics.dead,
          fired: metrics.schedules_fired,
        })}
      />
      <h2>{t("admin-jobs-queues")}</h2>
      <Counts counts={counts} queues={queues} states={states} />
      <h2>{t("admin-jobs-schedules")}</h2>
      <Schedules schedules={schedules} />
      <h2>{t("admin-jobs-jobs")}</h2>
      <form className="filters" role="search" aria-label={t("admin-jobs-filter-label")} onSubmit={onFilter}>
        <Field id="jobs-state" label={t("admin-jobs-state")}>
          {(control) => (
            <Select
              {...control}
              value={state}
              onValueChange={setState}
              placeholder={t("admin-jobs-every-state")}
              options={states.map((value) => ({ value, label: t(STATE_LABELS[value]) }))}
            />
          )}
        </Field>
        <Field id="jobs-queue" label={t("admin-jobs-queue")}>
          {(control) => (
            <Select
              {...control}
              value={queue}
              onValueChange={setQueue}
              placeholder={t("admin-jobs-every-queue")}
              options={queues.map((value) => ({ value, label: value }))}
            />
          )}
        </Field>
        <Field id="jobs-type" label={t("admin-jobs-job-type")}>
          {(control) => <TextInput {...control} type="search" value={type} onValueChange={setType} />}
        </Field>
        <div className="filters__actions">
          <Button type="submit">{t("common-filter")}</Button>
          {filtered && (
            <Link href={JOBS_URL} className="btn btn--ghost">
              {t("admin-jobs-reset")}
            </Link>
          )}
        </div>
      </form>
      <DataTable<JobRow>
        caption={t("admin-jobs-jobs")}
        rows={jobs.items}
        rowKey={(row) => row.id}
        empty={filtered ? t("admin-jobs-no-match") : t("admin-jobs-empty")}
        columns={[
          { key: "created", header: t("admin-jobs-created"), rowHeader: true, render: (row) => <Time value={row.created_at} /> },
          { key: "type", header: t("common-type"), render: (row) => <code>{row.job_type}</code> },
          { key: "queue", header: t("admin-jobs-queue"), render: (row) => row.queue },
          { key: "state", header: t("admin-jobs-state"), render: (row) => <Badge tone={TONES[row.state]}>{t(STATE_LABELS[row.state])}</Badge> },
          { key: "attempts", header: t("admin-jobs-attempts"), render: (row) => `${row.attempts} / ${row.max_attempts}` },
          {
            key: "details",
            header: t("admin-jobs-details"),
            render: (row) => (
              <details>
                <summary>{t("common-show")}</summary>
                {row.last_error !== null && <p className="field__error">{row.last_error}</p>}
                <pre className="audit__summary">
                  {JSON.stringify(
                    row.payload_erased ? { payload: t("admin-jobs-erased") } : { summary: row.summary },
                    null,
                    2,
                  )}
                </pre>
                <p>
                  {t("admin-jobs-from")} <code>{row.producer}</code>{t("admin-jobs-payload", { bytes: row.payload_bytes })}
                </p>
              </details>
            ),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (row) => (
              <>
                {(row.state === "dead" || row.state === "cancelled") && !row.payload_erased && (
                  <Button
                    onClick={() => {
                      router.post(jobUrl(row.id, "retry"), {}, { preserveScroll: true });
                    }}
                    aria-label={t("admin-jobs-retry-label", { type: row.job_type })}
                  >
                    {t("admin-jobs-retry")}
                  </Button>
                )}
                {(row.state === "pending" || row.state === "running") && (
                  <ConfirmAction
                    label={t("common-cancel")}
                    confirmLabel={t("admin-jobs-cancel-confirm")}
                    ariaLabel={t("admin-jobs-cancel-label", { type: row.job_type })}
                    title={t("admin-jobs-cancel-title")}
                    message={
                      row.state === "running"
                        ? t("admin-jobs-cancel-running")
                        : t("admin-jobs-cancel-pending")
                    }
                    onConfirm={() => {
                      router.post(jobUrl(row.id, "cancel"), {}, { preserveScroll: true });
                    }}
                  />
                )}
              </>
            ),
          },
        ]}
      />
      <Pagination total={jobs.total} limit={jobs.limit} offset={jobs.offset} path={JOBS_URL} query={filters} />
      <h2>{t("admin-jobs-purge-heading")}</h2>
      <PurgeForm queues={queues} />
    </>
  );
}
