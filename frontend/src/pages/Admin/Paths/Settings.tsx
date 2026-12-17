import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { CheckboxField, Field } from "../../../components/Field";
import { NumberInput, Select, TextArea } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { PathsNav } from "../../../components/PathsNav";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import { PATHS_SETTINGS_URL } from "../../../lib/routes";
import type { PathsSettingsProps } from "../../../types/contract";

type SettingsPayload = PathsSettingsProps["settings"];

const CASES = [
  { value: "redirect", label: messageId("admin-paths-case-redirect") },
  { value: "not_found", label: messageId("admin-paths-case-not-found") },
];

/** Address cleaning, the sitemap and robots.txt. */
export default function PathsSettings({ settings, default_robots, sitemap_url, robots_url }: PathsSettingsProps) {
  const t = useT();
  const form = useAppForm<SettingsPayload>(settings);
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", PATHS_SETTINGS_URL);
  };
  return (
    <>
      <PageHeader title={t("admin-paths-settings-title")} description={t("admin-paths-settings-description")} />
      <PathsNav current={PATHS_SETTINGS_URL} />
      <form className="form" onSubmit={onSubmit}>
        <CheckboxField
          id="settings-transliterate"
          label={t("admin-paths-transliterate")}
          checked={form.data.transliterate}
          errors={form.error("transliterate")}
          onCheckedChange={(value) => {
            form.set("transliterate", value);
          }}
        />
        <Field
          id="settings-case"
          label={t("admin-paths-case")}
          description={t("admin-paths-case-help")}
          errors={form.error("case")}
        >
          {(control) => (
            <Select
              {...control}
              value={form.data.case}
              options={CASES.map((option) => ({ value: option.value, label: t(option.label) }))}
              onValueChange={(value) => {
                form.set("case", value === "not_found" ? "not_found" : "redirect");
              }}
            />
          )}
        </Field>
        <CheckboxField
          id="settings-sitemap"
          label={t("admin-paths-sitemap")}
          description={t("admin-paths-sitemap-help")}
          checked={form.data.sitemap}
          errors={form.error("sitemap")}
          onCheckedChange={(value) => {
            form.set("sitemap", value);
          }}
        />
        <Field
          id="settings-redirects-per-item"
          label={t("admin-paths-redirects-per-item")}
          description={t("admin-paths-redirects-per-item-help")}
          errors={form.error("redirects_per_item")}
          required
        >
          {(control) => (
            <NumberInput
              {...control}
              integer
              min={1}
              max={1000}
              value={form.data.redirects_per_item}
              onValueChange={(value) => {
                form.set("redirects_per_item", value ?? 0);
              }}
            />
          )}
        </Field>
        <Field id="settings-robots" label={t("admin-paths-robots")} errors={form.error("robots")}>
          {(control) => (
            <TextArea
              {...control}
              rows={8}
              value={form.data.robots}
              onValueChange={(value) => {
                form.set("robots", value);
              }}
            />
          )}
        </Field>
        <div>
          <Button
            onClick={() => {
              form.set("robots", default_robots);
            }}
          >
            {t("admin-paths-robots-restore")}
          </Button>
        </div>
        <p>
          {t("admin-paths-view")} <a href={sitemap_url}>{t("admin-paths-the-sitemap")}</a> {t("admin-paths-and")} <a href={robots_url}>{t("admin-paths-robots")}</a> {t("admin-paths-as-seen")}
        </p>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t("common-save")}
          </Button>
        </div>
      </form>
    </>
  );
}
