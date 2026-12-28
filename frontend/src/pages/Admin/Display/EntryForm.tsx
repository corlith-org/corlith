import { Link } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { ArrangedList, SectionsEditor } from "../../../components/DisplayEditor";
import { CheckboxField, Field } from "../../../components/Field";
import { Select, TextArea, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { SettingsFields } from "../../../components/SettingsFields";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { displayUrl, entryFormUrl } from "../../../lib/routes";
import type { DisplayEntryFormProps, DisplaySection, EntryFormComponentDefinition, EntryFormPayload } from "../../../types/contract";
import type { JsonValue } from "../../../types/json";

interface Data {
  label: string;
  components: EntryFormComponentDefinition[];
  hidden: string[];
  sections: DisplaySection[];
}

/**
 * One entry form of a content type: which fields it offers, in what order and with which
 * input. A form can make a field required, never optional; a required field cannot be hidden.
 */
export default function DisplayEntryForm({ subtype, document, built_in, inputs, image_renditions }: DisplayEntryFormProps) {
  const t = useT();
  const form = useAppForm<Data>({ label: document.label, components: document.components, hidden: document.hidden, sections: document.sections });
  const [announcement, setAnnouncement] = useState("");
  form.transform((data): EntryFormPayload => data);
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", entryFormUrl(subtype.entity_type, subtype.name, document.name));
  };
  const definition = (name: string) => subtype.fields.find((field) => field.name === name);
  const labelOf = (name: string) => definition(name)?.label ?? name;
  const choices = (field: string) => (Object.hasOwn(inputs, field) ? (inputs[field] ?? []) : []);
  return (
    <>
      <PageHeader
        title={t("admin-display-entry-title", { label: document.label })}
        description={
          built_in
            ? t("admin-display-entry-description-built-in", { label: subtype.label, name: document.name })
            : t("admin-display-entry-description", { label: subtype.label, name: document.name })
        }
        actions={<Link href={displayUrl(subtype.entity_type, subtype.name)}>{t("admin-display-all")}</Link>}
      />
      <p className="visually-hidden" aria-live="polite">
        {announcement}
      </p>
      <form className="form" onSubmit={onSubmit}>
        <Field id="form-label" label={t("admin-display-name-shown")} errors={form.error("label")} required>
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
        <h2>{t("admin-display-fields-offered")}</h2>
        {form.error("hidden").length > 0 && <p className="field__errors">{form.error("hidden").join(" ")}</p>}
        <ArrangedList<EntryFormComponentDefinition>
          components={form.data.components}
          hidden={form.data.hidden}
          onChange={(components, hidden) => {
            form.update((data) => ({ ...data, components, hidden }));
          }}
          labelOf={labelOf}
          locked={(field) => definition(field)?.required ?? false}
          announce={setAnnouncement}
          errorsOf={(field) => [
            ...form.error(`components.${field}`),
            ...form.error(`components.${field}.input`),
            ...form.error(`components.${field}.settings`),
            ...form.error(`components.${field}.help`),
            ...form.error(`hidden.${field}`),
          ]}
          revive={(field) => ({ field, input: choices(field)[0]?.name ?? "json", settings: {}, required: false, help: "", section: null })}
          row={(component, update) => {
            const requiredByField = definition(component.field)?.required ?? false;
            return (
              <div className="arranged-list__controls">
                <Field id={`input-${component.field}`} label={t("admin-display-edited-with")}>
                  {(control) => (
                    <Select
                      {...control}
                      value={component.input}
                      options={choices(component.field).map((choice) => ({ value: choice.name, label: choice.label }))}
                      onValueChange={(input) => {
                        update({ ...component, input, settings: {} });
                      }}
                    />
                  )}
                </Field>
                <CheckboxField
                  id={`required-${component.field}`}
                  label={t("admin-display-required-in-form")}
                  description={requiredByField ? t("admin-display-required-by-field") : undefined}
                  checked={requiredByField || component.required}
                  disabled={requiredByField}
                  onCheckedChange={(required) => {
                    update({ ...component, required });
                  }}
                />
                <Field id={`help-${component.field}`} label={t("admin-display-help-text")} description={t("admin-display-help-text-help")}>
                  {(control) => (
                    <TextArea
                      {...control}
                      rows={2}
                      value={component.help}
                      onValueChange={(help) => {
                        update({ ...component, help });
                      }}
                    />
                  )}
                </Field>
                <Field id={`form-section-of-${component.field}`} label={t("admin-display-section-label")}>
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
                <SettingsFields
                  key={component.input}
                  id={`form-settings-${component.field}`}
                  of={labelOf(component.field)}
                  settings={choices(component.field).find((choice) => choice.name === component.input)?.settings ?? null}
                  value={component.settings as Record<string, JsonValue>}
                  renditions={image_renditions}
                  onChange={(settings) => {
                    update({ ...component, settings });
                  }}
                />
              </div>
            );
          }}
        />
        <h2>{t("admin-display-sections")}</h2>
        <SectionsEditor
          sections={form.data.sections}
          errorsOf={form.error}
          onChange={(sections) => {
            form.update((data) => ({
              ...data,
              sections,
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
