import { Link } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { ArrangedList, SectionsEditor } from "../../../components/DisplayEditor";
import { CheckboxField, Field } from "../../../components/Field";
import { JsonInput, Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import { displayUrl, presentationUrl } from "../../../lib/routes";
import type { DisplayPresentationProps, DisplaySection, LabelPlacement, PresentationComponent, PresentationPayload } from "../../../types/contract";
import type { JsonValue } from "../../../types/json";

const PLACEMENTS: { value: LabelPlacement; label: string }[] = [
  { value: "top", label: messageId("admin-display-label-top") },
  { value: "beside", label: messageId("admin-display-label-beside") },
  { value: "screen_reader", label: messageId("admin-display-label-screen-reader") },
  { value: "none", label: messageId("admin-display-label-none") },
];

/** What each built-in presenter's settings may hold (they are checked by the server). */
const SETTINGS_HINTS: Record<string, string> = {
  plain: messageId("admin-display-hint-plain"),
  formatted_summary: messageId("admin-display-hint-formatted-summary"),
  number: messageId("admin-display-hint-number"),
  yes_no: messageId("admin-display-hint-yes-no"),
  date_time: messageId("admin-display-hint-date-time"),
  link: messageId("admin-display-hint-link"),
  reference_label: messageId("admin-display-hint-reference-label"),
  image: messageId("admin-display-hint-image"),
};

const DEFAULT_PLACEMENT: LabelPlacement = "top";

const isPlacement = (value: string): value is LabelPlacement => PLACEMENTS.some((placement) => placement.value === value);

interface Data {
  label: string;
  components: PresentationComponent[];
  hidden: string[];
  sections: DisplaySection[];
  byline: boolean;
}

/** One presentation of a content type: which fields it shows, in what order and how. */
export default function DisplayPresentation({ subtype, document, built_in, presenters, image_renditions }: DisplayPresentationProps) {
  const t = useT();
  const form = useAppForm<Data>({ label: document.label, components: document.components, hidden: document.hidden, sections: document.sections, byline: document.byline });
  const [announcement, setAnnouncement] = useState("");
  form.transform((data): PresentationPayload => data);
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", presentationUrl(subtype.entity_type, subtype.name, document.name));
  };
  const labelOf = (name: string) => subtype.fields.find((field) => field.name === name)?.label ?? name;
  const hint = (presenter: string) => (Object.hasOwn(SETTINGS_HINTS, presenter) ? t(SETTINGS_HINTS[presenter] ?? "") : undefined);
  const choices = (field: string) => (Object.hasOwn(presenters, field) ? (presenters[field] ?? []) : []);
  return (
    <>
      <PageHeader
        title={t("admin-display-presentation-title", { label: document.label })}
        description={
          built_in
            ? document.name === "full"
              ? t("admin-display-presentation-description-full", { label: subtype.label, name: document.name })
              : t("admin-display-presentation-description-listings", { label: subtype.label, name: document.name })
            : t("admin-display-presentation-description", { label: subtype.label, name: document.name })
        }
        actions={<Link href={displayUrl(subtype.entity_type, subtype.name)}>{t("admin-display-all")}</Link>}
      />
      <p className="visually-hidden" aria-live="polite">
        {announcement}
      </p>
      <form className="form" onSubmit={onSubmit}>
        <Field id="presentation-label" label={t("admin-display-name-shown")} errors={form.error("label")} required>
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
        {document.name !== "summary" && (
          <CheckboxField
            id="presentation-byline"
            label={t("admin-display-byline")}
            description={t("admin-display-byline-help")}
            checked={form.data.byline}
            onCheckedChange={(byline) => {
              form.set("byline", byline);
            }}
          />
        )}
        <h2>{t("admin-display-fields-shown")}</h2>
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
          revive={(field) => ({ field, presenter: choices(field)[0]?.name ?? "code", settings: {}, label: DEFAULT_PLACEMENT, section: null })}
          row={(component, update) => (
            <div className="arranged-list__controls">
              <Field id={`presenter-${component.field}`} label={t("admin-display-shown-as")}>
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
              <Field id={`label-${component.field}`} label={t("admin-display-label")}>
                {(control) => (
                  <Select
                    {...control}
                    value={component.label}
                    options={PLACEMENTS.map((placement) => ({ value: placement.value, label: t(placement.label) }))}
                    onValueChange={(label) => {
                      if (isPlacement(label)) {
                        update({ ...component, label });
                      }
                    }}
                  />
                )}
              </Field>
              <Field id={`section-of-${component.field}`} label={t("admin-display-section-label")}>
                {(control) => (
                  <Select
                    {...control}
                    value={component.section ?? ""}
                    placeholder={t("admin-display-none-option")}
                    options={form.data.sections.map((section) => ({ value: section.name, label: section.label }))}
                    onValueChange={(section) => {
                      update({ ...component, section: section === "" ? null : section });
                    }}
                  />
                )}
              </Field>
              <Field
                id={`settings-${component.field}`}
                label={t("admin-display-settings")}
                description={[hint(component.presenter), component.presenter === "image" && image_renditions.length > 0 ? t("admin-display-image-renditions", { renditions: image_renditions.join(", ") }) : undefined]
                  .filter(Boolean)
                  .join(" ")}
              >
                {(control) => (
                  <JsonInput
                    // Another one starts with empty settings, so the text starts anew as well.
                    key={component.presenter}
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
        <h2>{t("admin-display-sections")}</h2>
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
            {t("common-save")}
          </Button>
          <Link href={displayUrl(subtype.entity_type, subtype.name)}>{t("common-cancel")}</Link>
        </div>
      </form>
    </>
  );
}
