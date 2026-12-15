import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { CheckboxField, Field } from "../../../components/Field";
import { Select, TextArea } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { PathsNav } from "../../../components/PathsNav";
import { useAppForm } from "../../../hooks/useAppForm";
import { PATHS_SETTINGS_URL } from "../../../lib/routes";
import type { PathsSettingsProps } from "../../../types/contract";

type SettingsPayload = PathsSettingsProps["settings"];

const CASES = [
  { value: "redirect", label: "Redirect to the stored spelling" },
  { value: "not_found", label: "Answer not found" },
];

/** Address cleaning, the sitemap and robots.txt. */
export default function PathsSettings({ settings, default_robots, sitemap_url, robots_url }: PathsSettingsProps) {
  const form = useAppForm<SettingsPayload>(settings);
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", PATHS_SETTINGS_URL);
  };
  return (
    <>
      <PageHeader title="Address settings" description="How addresses are written, and what search engines are told." />
      <PathsNav current={PATHS_SETTINGS_URL} />
      <form className="form" onSubmit={onSubmit}>
        <CheckboxField
          id="settings-transliterate"
          label="Turn accented and non-Latin letters into plain ones in generated addresses"
          checked={form.data.transliterate}
          errors={form.error("transliterate")}
          onCheckedChange={(value) => {
            form.set("transliterate", value);
          }}
        />
        <Field
          id="settings-case"
          label="An address in the wrong letter case"
          description="What a visitor gets who types an address with different upper and lower case letters than the stored one."
          errors={form.error("case")}
        >
          {(control) => (
            <Select
              {...control}
              value={form.data.case}
              options={CASES}
              onValueChange={(value) => {
                form.set("case", value === "not_found" ? "not_found" : "redirect");
              }}
            />
          )}
        </Field>
        <CheckboxField
          id="settings-sitemap"
          label="Publish a sitemap"
          description="Lists the front page and every item a visitor who is not signed in may view, except those hidden from search engines."
          checked={form.data.sitemap}
          errors={form.error("sitemap")}
          onCheckedChange={(value) => {
            form.set("sitemap", value);
          }}
        />
        <Field id="settings-robots" label="robots.txt" errors={form.error("robots")}>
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
            Restore the default robots.txt
          </Button>
        </div>
        <p>
          View <a href={sitemap_url}>the sitemap</a> and <a href={robots_url}>robots.txt</a> as visitors and search engines see them.
        </p>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            Save
          </Button>
        </div>
      </form>
    </>
  );
}
