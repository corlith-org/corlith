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
import { JOBS_PURGE_URL, JOBS_URL, jobUrl } from "../../../lib/routes";
import { buildUrl } from "../../../lib/url";
import type { JobRow, JobState, JobsIndexProps, ScheduleRow } from "../../../types/contract";

const TONES: Record<JobState, Tone> = {
  pending: "info",
  running: "info",
  succeeded: "success",
  dead: "danger",
  cancelled: "neutral",
};

const FINISHED: JobState[] = ["succeeded", "dead", "cancelled"];

/** Counts of the jobs in each queue, by state. */
function Counts({ counts, queues, states }: Pick<JobsIndexProps, "counts" | "queues" | "states">) {
  const count = (queue: string, state: JobState) =>
    counts.find((row) => row.queue === queue && row.state === state)?.count ?? 0;
  return (
    <div className="table-wrap">
      <table className="table">
        <caption className="visually-hidden">Jobs per queue and state</caption>
        <thead>
          <tr>
            <th scope="col">Queue</th>
            {states.map((state) => (
              <th key={state} scope="col">
                {state}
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
    </div>
  );
}

/** Delete finished jobs in one state older than some hours. */
function PurgeForm({ queues }: { queues: string[] }) {
  const [state, setState] = useState("succeeded");
  const [hours, setHours] = useState<number | null>(24);
  const [queue, setQueue] = useState("");
  return (
    <form
      className="filters"
      aria-label="Delete finished jobs"
      onSubmit={(event) => {
        event.preventDefault();
      }}
    >
      <Field id="purge-state" label="Delete">
        {(control) => (
          <Select
            {...control}
            value={state}
            onValueChange={setState}
            options={FINISHED.map((value) => ({ value, label: `${value} jobs` }))}
          />
        )}
      </Field>
      <Field id="purge-hours" label="Finished at least (hours) ago">
        {(control) => <NumberInput {...control} integer value={hours} onValueChange={setHours} />}
      </Field>
      <Field id="purge-queue" label="Only in queue">
        {(control) => (
          <Select
            {...control}
            value={queue}
            onValueChange={setQueue}
            placeholder="Every queue"
            options={queues.map((value) => ({ value, label: value }))}
          />
        )}
      </Field>
      <div className="filters__actions">
        <ConfirmAction
          label="Delete…"
          ariaLabel="Delete the chosen jobs"
          title={`Delete ${state} jobs?`}
          message={`Every ${state} job${queue === "" ? "" : ` of the ${queue} queue`} that finished at least ${hours ?? 0} hour(s) ago is deleted for good.`}
          onConfirm={() => {
            router.post(JOBS_PURGE_URL, { state, older_than_hours: hours ?? 0, queue }, { preserveScroll: true });
          }}
        />
      </div>
    </form>
  );
}

function Schedules({ schedules }: { schedules: ScheduleRow[] }) {
  return (
    <DataTable<ScheduleRow>
      caption="Schedules"
      rows={schedules}
      rowKey={(row) => row.name}
      empty="No schedules."
      columns={[
        { key: "name", header: "Schedule", rowHeader: true, render: (row) => <code>{row.name}</code> },
        { key: "spec", header: "Timing", render: (row) => (row.spec === "" ? "—" : <code>{row.spec}</code>) },
        { key: "next", header: "Next run", render: (row) => (row.next_at === null ? "—" : <Time value={row.next_at} />) },
        {
          key: "last",
          header: "Last run",
          render: (row) => (row.last_fired_at === null ? "Never" : <Time value={row.last_fired_at} />),
        },
        {
          key: "registered",
          header: "Status",
          render: (row) =>
            row.registered ? <Badge tone="success">Active</Badge> : <Badge tone="warning">Not registered</Badge>,
        },
      ]}
    />
  );
}

/** The background job queue: counts, the list (summaries only), schedules and actions. */
export default function JobsIndex({ counts, queues, states, jobs, filters, schedules, metrics }: JobsIndexProps) {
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
        title="Background jobs"
        description={`This server: ${metrics.succeeded} succeeded, ${metrics.retried} retried, ${metrics.dead} dead, ${metrics.schedules_fired} schedule runs since it started.`}
      />
      <h2>Queues</h2>
      <Counts counts={counts} queues={queues} states={states} />
      <h2>Schedules</h2>
      <Schedules schedules={schedules} />
      <h2>Jobs</h2>
      <form className="filters" role="search" aria-label="Filter the jobs" onSubmit={onFilter}>
        <Field id="jobs-state" label="State">
          {(control) => (
            <Select
              {...control}
              value={state}
              onValueChange={setState}
              placeholder="Every state"
              options={states.map((value) => ({ value, label: value }))}
            />
          )}
        </Field>
        <Field id="jobs-queue" label="Queue">
          {(control) => (
            <Select
              {...control}
              value={queue}
              onValueChange={setQueue}
              placeholder="Every queue"
              options={queues.map((value) => ({ value, label: value }))}
            />
          )}
        </Field>
        <Field id="jobs-type" label="Job type">
          {(control) => <TextInput {...control} type="search" value={type} onValueChange={setType} />}
        </Field>
        <div className="filters__actions">
          <Button type="submit">Filter</Button>
          {filtered && (
            <Link href={JOBS_URL} className="btn btn--ghost">
              Reset
            </Link>
          )}
        </div>
      </form>
      <DataTable<JobRow>
        caption="Jobs"
        rows={jobs.items}
        rowKey={(row) => row.id}
        empty={filtered ? "No job matches these filters." : "No jobs yet."}
        columns={[
          { key: "created", header: "Created", rowHeader: true, render: (row) => <Time value={row.created_at} /> },
          { key: "type", header: "Type", render: (row) => <code>{row.job_type}</code> },
          { key: "queue", header: "Queue", render: (row) => row.queue },
          { key: "state", header: "State", render: (row) => <Badge tone={TONES[row.state]}>{row.state}</Badge> },
          { key: "attempts", header: "Attempts", render: (row) => `${row.attempts} / ${row.max_attempts}` },
          {
            key: "details",
            header: "Details",
            render: (row) => (
              <details>
                <summary>Show</summary>
                {row.last_error !== null && <p className="field__error">{row.last_error}</p>}
                <pre className="audit__summary">
                  {JSON.stringify(
                    row.payload_erased ? { payload: "erased when the job finished" } : { summary: row.summary },
                    null,
                    2,
                  )}
                </pre>
                <p>
                  From <code>{row.producer}</code>, {row.payload_bytes} byte payload (never shown).
                </p>
              </details>
            ),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">Actions</span>,
            className: "table__actions",
            render: (row) => (
              <>
                {(row.state === "dead" || row.state === "cancelled") && !row.payload_erased && (
                  <Button
                    onClick={() => {
                      router.post(jobUrl(row.id, "retry"), {}, { preserveScroll: true });
                    }}
                    aria-label={`Retry ${row.job_type} job`}
                  >
                    Retry
                  </Button>
                )}
                {(row.state === "pending" || row.state === "running") && (
                  <ConfirmAction
                    label="Cancel"
                    confirmLabel="Cancel job"
                    ariaLabel={`Cancel ${row.job_type} job`}
                    title="Cancel this job?"
                    message={
                      row.state === "running"
                        ? "The job is running: its worker is asked to stop it."
                        : "The job will not run."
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
      <h2>Delete finished jobs</h2>
      <PurgeForm queues={queues} />
    </>
  );
}
