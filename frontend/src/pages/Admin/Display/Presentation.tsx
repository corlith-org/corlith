import { Link } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { ArrangedList, SectionsEditor } from "../../../components/DisplayEditor";
import { Field } from "../../../components/Field";
import { JsonInput, Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { displayUrl, presentationUrl } from "../../../lib/routes";
import type { DisplayPresentationProps, DisplaySection, LabelPlacement, PresentationComponent, PresentationPayload } from "../../../types/contract";
import type { JsonValue } from "../../../types/json";

const PLACEMENTS: { value: LabelPlacement; label: string }[] = [
  { value: "top", label: "Above the value" },
  { value: "beside", label: "Beside the value" },
  { value: "screen_reader", label: "For screen readers only" },
  { value: "none", label: "Not shown" },
];

/** What each built-in presenter's settings may hold (they are checked by the server). */
const SETTINGS_HINTS: Record<string, string> = {
  plain: "max_chars (1–10000): shorten at a word.",
  formatted_summary: "max_chars (50–5000, default 300).",
  number: "decimals (0–10), thousands (true or false), prefix and suffix (up to 16 characters).",
  yes_no: "true_label and false_label (up to 64 characters).",
  date_time: 'style: "date", "date_time" or "relative".',
  link: "text: the link text (up to 128 characters; default the address).",
  reference_label: "link (true or false): link to the item's page.",
  image: "style: one of the site's image styles.",
};

const isPlacement = (value: string): value is LabelPlacement => PLACEMENTS.some((placement) => placement.value === value);

interface Data {
  label: string;
  components: PresentationComponent[];
  hidden: string[];
  sections: DisplaySection[];
}

/** One presentation of a content type: which fields it shows, in what order and how. */
export default function DisplayPresentation({ bundle, document, built_in, presenters, image_styles }: DisplayPresentationProps) {
  const form = useAppForm<Data>({ label: document.label, components: document.components, hidden: document.hidden, sections: document.sections });
  const [announcement, setAnnouncement] = useState("");
  form.transform((data): PresentationPayload => data);
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", presentationUrl(bundle.entity_type, bundle.name, document.name));
  };
  const labelOf = (name: string) => bundle.fields.find((field) => field.name === name)?.label ?? name;
  const choices = (field: string) => (Object.hasOwn(presenters, field) ? (presenters[field] ?? []) : []);
  return (
    <>
      <PageHeader
        title={`Presentation: ${document.label}`}
        description={`How ${bundle.label} items are shown${built_in ? (document.name === "full" ? " on their own page" : " in listings") : ""}. Machine name ${document.name}.`}
        actions={<Link href={displayUrl(bundle.entity_type, bundle.name)}>All presentations and forms</Link>}
      />
      <p className="visually-hidden" aria-live="polite">
        {announcement}
      </p>
      <form className="form" onSubmit={onSubmit}>
        <Field id="presentation-label" label="Name shown" errors={form.error("label")} required>
          {(control) => (
            <TextInput
              {...control}
              value={form.data.label}
              onValueChange={(label) => {
                form.set("label", label);
              }}
            />
          )}
        </Field>
        <h2>Fields shown</h2>
        <ArrangedList<PresentationComponent>
          components={form.data.components}
          hidden={form.data.hidden}
          onChange={(components, hidden) => {
            form.update((data) => ({ ...data, components, hidden }));
          }}
          labelOf={labelOf}
          announce={setAnnouncement}
          errorsOf={(field) => [
            ...form.error(`components.${field}`),
            ...form.error(`components.${field}.presenter`),
            ...form.error(`components.${field}.settings`),
            ...form.error(`components.${field}.section`),
          ]}
          revive={(field) => ({ field, presenter: choices(field)[0]?.name ?? "code", settings: {}, label: "top", section: null })}
          row={(component, update) => (
            <div className="arranged-list__controls">
              <Field id={`presenter-${component.field}`} label="Shown as">
                {(control) => (
                  <Select
                    {...control}
                    value={component.presenter}
                    options={choices(component.field).map((choice) => ({ value: choice.name, label: choice.label }))}
                    onValueChange={(presenter) => {
                      update({ ...component, presenter, settings: {} });
                    }}
                  />
                )}
              </Field>
              <Field id={`label-${component.field}`} label="Label">
                {(control) => (
                  <Select
                    {...control}
                    value={component.label}
                    options={PLACEMENTS}
                    onValueChange={(label) => {
                      if (isPlacement(label)) {
                        update({ ...component, label });
                      }
                    }}
                  />
                )}
              </Field>
              <Field id={`section-of-${component.field}`} label="Section">
                {(control) => (
                  <Select
                    {...control}
                    value={component.section ?? ""}
                    placeholder="- None -"
                    options={form.data.sections.map((section) => ({ value: section.name, label: section.label }))}
                    onValueChange={(section) => {
                      update({ ...component, section: section === "" ? null : section });
                    }}
                  />
                )}
              </Field>
              <Field
                id={`settings-${component.field}`}
                label="Settings (JSON)"
                description={[SETTINGS_HINTS[component.presenter], component.presenter === "image" && image_styles.length > 0 ? `Image styles: ${image_styles.join(", ")}.` : undefined]
                  .filter(Boolean)
                  .join(" ")}
              >
                {(control) => (
                  <JsonInput
                    {...control}
                    objectOnly
                    rows={2}
                    value={component.settings as JsonValue}
                    onValueChange={(settings) => {
                      update({ ...component, settings: settings !== null && typeof settings === "object" && !Array.isArray(settings) ? settings : {} });
                    }}
                  />
                )}
              </Field>
            </div>
          )}
        />
        <h2>Sections</h2>
        <SectionsEditor
          sections={form.data.sections}
          errorsOf={form.error}
          onChange={(sections) => {
            form.update((data) => ({
              ...data,
              sections,
              // A component whose section is gone is shown at the top level.
              components: data.components.map((component) =>
                component.section !== null && component.section !== undefined && !sections.some((section) => section.name === component.section)
                  ? { ...component, section: null }
                  : component,
              ),
            }));
          }}
        />
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            Save
          </Button>
          <Link href={displayUrl(bundle.entity_type, bundle.name)}>Cancel</Link>
        </div>
      </form>
    </>
  );
}
