import { Link } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { Badge, Notice, Time } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { useT } from "../../../hooks/useMessages";
import { JOBS_URL } from "../../../lib/routes";
import type { JobAttempt, JobShowProps } from "../../../types/contract";
import { JobActions } from "./JobActions";
import { OUTCOME_LABELS, STATE_LABELS, STATE_TONES } from "./states";

/** One job: how it stands, why its attempts failed and what may be done. Never its payload. */
export default function JobShow({ job, attempts, queue_paused, can_retry, can_cancel }: JobShowProps) {
  const t = useT();
  const times: [string, string | null][] = [
    [t("admin-jobs-created"), job.created_at],
    [t("admin-jobs-due"), job.run_at],
    [t("admin-jobs-started"), job.started_at],
    [t("admin-jobs-finished"), job.finished_at],
  ];
  return (
    <>
      <PageHeader title={t("admin-jobs-show-title", { type: job.job_type })} />
      <p>
        <Link href={JOBS_URL}>{t("admin-jobs-all")}</Link>
      </p>
      {queue_paused && job.state === "pending" && <Notice level="warning">{t("admin-jobs-queue-is-paused")}</Notice>}
      <dl className="details">
        <dt>{t("admin-jobs-id")}</dt>
        <dd>
          <code>{job.id}</code>
        </dd>
        <dt>{t("admin-jobs-state")}</dt>
        <dd>
          <Badge tone={STATE_TONES[job.state]}>{t(STATE_LABELS[job.state])}</Badge>
          {job.state === "running" && job.cancel_requested && <> {t("admin-jobs-stopping")}</>}
        </dd>
        <dt>{t("admin-jobs-queue")}</dt>
        <dd>
          {job.queue} {queue_paused && <Badge tone="warning">{t("admin-jobs-paused")}</Badge>}
        </dd>
        <dt>{t("admin-jobs-producer")}</dt>
        <dd>
          <code>{job.producer}</code>
        </dd>
        <dt>{t("admin-jobs-priority")}</dt>
        <dd>{job.priority}</dd>
        <dt>{t("admin-jobs-attempts")}</dt>
        <dd>{`${job.attempts} / ${job.max_attempts}`}</dd>
        {times.map(([label, at]) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd>{at === null ? "—" : <Time value={at} />}</dd>
          </div>
        ))}
        {job.locked_by !== null && (
          <>
            <dt>{t("admin-jobs-worker")}</dt>
            <dd>
              <code>{job.locked_by}</code>
            </dd>
          </>
        )}
        {job.last_error !== null && (
          <>
            <dt>{t("admin-jobs-last-error")}</dt>
            <dd className="prewrap">{job.last_error}</dd>
          </>
        )}
      </dl>
      <h2>{t("admin-jobs-failed-attempts")}</h2>
      <DataTable<JobAttempt>
        caption={t("admin-jobs-failed-attempts")}
        rows={attempts}
        rowKey={(row) => `${row.attempt} ${row.ended_at}`}
        empty={t("admin-jobs-no-failed-attempts")}
        columns={[
          { key: "attempt", header: t("admin-jobs-attempt"), rowHeader: true, render: (row) => row.attempt },
          { key: "outcome", header: t("admin-jobs-outcome"), render: (row) => <Badge tone="danger">{t(OUTCOME_LABELS[row.outcome])}</Badge> },
          { key: "error", header: t("admin-jobs-reason"), render: (row) => <span className="prewrap">{row.error}</span> },
          { key: "started", header: t("admin-jobs-started"), render: (row) => <Time value={row.started_at} /> },
          { key: "ended", header: t("admin-jobs-ended"), render: (row) => <Time value={row.ended_at} /> },
          { key: "worker", header: t("admin-jobs-worker"), render: (row) => (row.worker === null ? "—" : <code>{row.worker}</code>) },
        ]}
      />
      <h2>{t("admin-jobs-summary")}</h2>
      {job.sensitive && <p>{t("admin-jobs-private")}</p>}
      {job.payload_erased ? <p>{t("admin-jobs-erased")}</p> : <pre className="audit__summary">{JSON.stringify(job.summary, null, 2)}</pre>}
      <h2>{t("admin-jobs-actions")}</h2>
      {can_retry || can_cancel ? <JobActions job={job} canRetry={can_retry} canCancel={can_cancel} /> : <p>{t("admin-jobs-no-actions")}</p>}
    </>
  );
}
