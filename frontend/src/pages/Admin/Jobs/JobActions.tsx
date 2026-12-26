import { router } from "@inertiajs/react";
import { Button } from "../../../components/Button";
import { ConfirmAction } from "../../../components/Dialog";
import { useT } from "../../../hooks/useMessages";
import { jobUrl } from "../../../lib/routes";
import type { JobRow } from "../../../types/contract";

export interface JobActionsProps {
  job: Pick<JobRow, "id" | "job_type" | "state">;
  canRetry: boolean;
  canCancel: boolean;
}

/** What may be done with a job, in the list and on its own page. */
export function JobActions({ job, canRetry, canCancel }: JobActionsProps) {
  const t = useT();
  return (
    <>
      {canRetry && (
        <Button
          onClick={() => {
            router.post(jobUrl(job.id, "retry"), {}, { preserveScroll: true });
          }}
          aria-label={t("admin-jobs-retry-label", { type: job.job_type })}
        >
          {t("admin-jobs-retry")}
        </Button>
      )}
      {canCancel && (
        <ConfirmAction
          label={t("common-cancel")}
          confirmLabel={t("admin-jobs-cancel-confirm")}
          ariaLabel={t("admin-jobs-cancel-label", { type: job.job_type })}
          title={t("admin-jobs-cancel-title")}
          message={job.state === "running" ? t("admin-jobs-cancel-running") : t("admin-jobs-cancel-pending")}
          onConfirm={() => {
            router.post(jobUrl(job.id, "cancel"), {}, { preserveScroll: true });
          }}
        />
      )}
    </>
  );
}
