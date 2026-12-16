import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { SCHEDULED_SETTINGS_URL } from "../../../lib/routes";
import type { ScheduledProps } from "../../../types/contract";

/** The pending scheduled changes of the items the user may view, soonest first. */
export default function Scheduled({ items, time_zone, can_administer }: ScheduledProps) {
  const t = useT();
  const form = useAppForm({ time_zone });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", SCHEDULED_SETTINGS_URL);
  };
  return (
    <>
      <PageHeader title={t("admin-content-scheduled-title")} description={t("admin-content-scheduled-description", { zone: time_zone })} />
      {items.length === 0 ? (
        <p>{t("admin-content-scheduled-empty")}</p>
      ) : (
        <table className="table">
          <caption className="visually-hidden">{t("admin-content-scheduled-caption")}</caption>
          <thead>
            <tr>
              <th scope="col">{t("admin-content-scheduled-when", { zone: time_zone })}</th>
              <th scope="col">{t("admin-content-item")}</th>
              <th scope="col">{t("admin-content-scheduled-change")}</th>
              <th scope="col">{t("admin-content-scheduled-by")}</th>
            </tr>
          </thead>
          <tbody>
            {items.map((item) => (
              <tr key={item.id}>
                <td>
                  <time dateTime={item.run_at}>{item.local.replace("T", " ")}</time>
                </td>
                <td>
                  <Link href={item.edit_url}>{item.title}</Link>
                </td>
                <td>{item.action === "publish" ? t("admin-content-action-publish") : t("admin-content-action-unpublish")}</td>
                <td>{item.scheduled_by ?? "—"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {can_administer && (
        <form className="form" onSubmit={onSubmit}>
          <Field id="time_zone" label={t("admin-content-zone")} description={t("admin-content-zone-description")} errors={form.error("time_zone")}>
            {(control) => (
              <TextInput
                {...control}
                value={form.data.time_zone}
                onValueChange={(value) => {
                  form.set("time_zone", value);
                }}
              />
            )}
          </Field>
          <div className="form__actions">
            <Button type="submit" disabled={form.processing}>
              {t("admin-content-zone-save")}
            </Button>
          </div>
        </form>
      )}
    </>
  );
}
