import type { SubmitEvent } from "react";
import { useAppForm } from "../hooks/useAppForm";
import { useT } from "../hooks/useMessages";
import { scheduleUrl } from "../lib/routes";
import type { ScheduleState } from "../types/contract";
import { Button } from "./Button";
import { Field } from "./Field";

interface ScheduleData {
  publish_at: string;
  unpublish_at: string;
  /** The revision this form shows: the server refuses a schedule set on another one. */
  revision_id: string;
  /** The zone these times are in: the server refuses them when the site has another since. */
  time_zone: string;
}

/**
 * Publish-at and unpublish-at of an item, as wall-clock times in the site's time zone (the
 * server stores them in UTC). Empty clears one. Only for users who may schedule.
 */
export function ScheduleFields({ entityType, id, schedule }: { entityType: string; id: string; schedule: ScheduleState }) {
  const t = useT();
  const form = useAppForm<ScheduleData>({
    publish_at: schedule.publish?.local ?? "",
    unpublish_at: schedule.unpublish?.local ?? "",
    revision_id: schedule.revision_id,
    time_zone: schedule.time_zone,
  });
  if (!schedule.allowed) {
    return null;
  }
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", scheduleUrl(entityType, id));
  };
  const zone = t("admin-content-schedule-zone", { zone: schedule.time_zone });
  return (
    <form className="form schedule" onSubmit={onSubmit} aria-labelledby="schedule-heading">
      <h2 id="schedule-heading">{t("admin-content-schedule")}</h2>
      <p className="field__description">
        {t("admin-content-schedule-help-before")} {zone} {t("admin-content-schedule-help-after")}
      </p>
      {schedule.publish && !schedule.publish.current && (
        <p className="field__description" role="status">
          {t("admin-content-schedule-stale")}
        </p>
      )}
      <Field id="publish_at" label={t("admin-content-publish-at")} description={zone} errors={form.error("publish_at")}>
        {(control) => (
          // The site's wall-clock time as typed: no conversion through the browser's zone.
          <input
            {...control}
            type="datetime-local"
            className="input"
            value={form.data.publish_at}
            onChange={(event) => {
              form.set("publish_at", event.target.value);
            }}
          />
        )}
      </Field>
      <Field id="unpublish_at" label={t("admin-content-unpublish-at")} description={zone} errors={form.error("unpublish_at")}>
        {(control) => (
          // The site's wall-clock time as typed: no conversion through the browser's zone.
          <input
            {...control}
            type="datetime-local"
            className="input"
            value={form.data.unpublish_at}
            onChange={(event) => {
              form.set("unpublish_at", event.target.value);
            }}
          />
        )}
      </Field>
      <div className="form__actions">
        <Button type="submit" disabled={form.processing}>
          {t("admin-content-schedule-save")}
        </Button>
      </div>
    </form>
  );
}
