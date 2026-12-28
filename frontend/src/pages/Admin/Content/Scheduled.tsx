import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { Field } from "../../../components/Field";
import { NumberInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { TimeZoneForm } from "../../../components/TimeZoneForm";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { useShared } from "../../../hooks/useShared";
import { PREVIEW_LINKS_SETTINGS_URL } from "../../../lib/routes";
import type { ScheduledProps } from "../../../types/contract";

/** The longest a link that shares a preview may last. */
function LongestLinkForm({ max_days, limit }: ScheduledProps["preview_links"]) {
  const t = useT();
  const form = useAppForm<{ max_days: number | null }>({ max_days });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", PREVIEW_LINKS_SETTINGS_URL);
  };
  return (
    <form className="form" onSubmit={onSubmit}>
      <Field id="max_days" label={t("admin-content-preview-max")} description={t("admin-content-preview-max-description", { max: limit })} errors={form.error("max_days")} required>
        {(control) => (
          <NumberInput
            {...control}
            integer
            min={1}
            max={limit}
            value={form.data.max_days}
            onValueChange={(days) => {
              form.set("max_days", days);
            }}
          />
        )}
      </Field>
      <div className="form__actions">
        <Button type="submit" disabled={form.processing}>
          {t("admin-content-preview-max-save")}
        </Button>
      </div>
    </form>
  );
}

/** The pending scheduled changes of the items the user may view, soonest first. */
export default function Scheduled({ items, time_zone, can_administer, settings_url, preview_links }: ScheduledProps) {
  const t = useT();
  const { site } = useShared();
  return (
    <>
      <PageHeader title={t("admin-content-scheduled-title")} description={t("admin-content-scheduled-description", { zone: time_zone })} />
      <DataTable
        caption={t("admin-content-scheduled-caption")}
        columns={[
          { key: "when", header: t("admin-content-scheduled-when", { zone: time_zone }), render: (item) => <time dateTime={item.run_at}>{item.local.replace("T", " ")}</time> },
          { key: "item", header: t("admin-content-item"), rowHeader: true, render: (item) => <Link href={item.edit_url}>{item.title}</Link> },
          { key: "change", header: t("admin-content-scheduled-change"), render: (item) => (item.action === "publish" ? t("admin-content-action-publish") : t("admin-content-action-unpublish")) },
          { key: "by", header: t("admin-content-scheduled-by"), render: (item) => item.scheduled_by ?? "—" },
        ]}
        rows={items}
        rowKey={(item) => item.id}
        empty={t("admin-content-scheduled-empty")}
      />
      {can_administer &&
        (settings_url === null ? (
          <TimeZoneForm chosen={site.time_zone ?? null} />
        ) : (
          <p>
            <Link href={settings_url}>{t("admin-content-zone-change")}</Link>
          </p>
        ))}
      {can_administer && <LongestLinkForm {...preview_links} />}
    </>
  );
}
