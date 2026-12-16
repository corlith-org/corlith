import { Link } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Field } from "../../../components/Field";
import { FieldDefinitionEditor } from "../../../components/FieldDefinitionEditor";
import { TextArea, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { TranslateLink } from "../../../components/TranslateLink";
import { useT } from "../../../hooks/useMessages";
import { useAppForm } from "../../../hooks/useAppForm";
import { cleanSettings, toEditable, type EditableField } from "../../../lib/field-settings";
import { humanize, MACHINE_NAME_PATTERN, toMachineName } from "../../../lib/format";
import { structureUrl } from "../../../lib/routes";
import type { Subtype, StructureFormProps } from "../../../types/contract";

interface SubtypeFormData {
  entity_type: string;
  name: string;
  label: string;
  description: string;
  fields: EditableField[];
}

export default function StructureForm({ entity_type, subtype, field_types }: StructureFormProps) {
  const t = useT();
  const form = useAppForm<SubtypeFormData>({
    entity_type,
    name: subtype?.name ?? "",
    label: subtype?.label ?? "",
    description: subtype?.description ?? "",
    fields: (subtype?.fields ?? []).map(toEditable),
  });
  // A new subtype's machine name follows its label until edited by hand.
  const [nameEdited, setNameEdited] = useState(subtype !== null);
  form.transform(
    (data): Subtype => ({ ...data, fields: data.fields.map((field) => ({ ...field, settings: cleanSettings(field) })) }),
  );
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (subtype) {
      form.submit("put", structureUrl(entity_type, subtype.name));
    } else {
      form.submit("post", structureUrl(entity_type));
    }
  };
  return (
    <>
      <PageHeader
        title={subtype ? t("admin-structure-edit", { label: subtype.label }) : t("admin-structure-add", { type: humanize(entity_type) })}
        actions={subtype ? <TranslateLink document={`subtype.${entity_type}.${subtype.name}`} /> : undefined}
      />
      <form className="form" onSubmit={onSubmit}>
        <Field id="label" label={t("admin-structure-name")} errors={form.error("label")} required>
          {(control) => (
            <TextInput
              {...control}
              value={form.data.label}
              onValueChange={(label) => {
                form.update((data) => ({ ...data, label, name: nameEdited ? data.name : toMachineName(label) }));
              }}
            />
          )}
        </Field>
        <Field
          id="name"
          label={t("admin-structure-machine-name")}
          errors={form.error("name")}
          required
          description={subtype ? t("admin-structure-machine-name-rename") : t("admin-structure-machine-name-new")}
        >
          {(control) => (
            <TextInput
              {...control}
              className="input--code"
              pattern={MACHINE_NAME_PATTERN}
              readOnly={subtype !== null}
              value={form.data.name}
              onValueChange={(name) => {
                setNameEdited(true);
                form.set("name", name);
              }}
            />
          )}
        </Field>
        <Field id="description" label={t("admin-structure-description")} errors={form.error("description")}>
          {(control) => (
            <TextArea
              {...control}
              rows={2}
              value={form.data.description}
              onValueChange={(description) => {
                form.set("description", description);
              }}
            />
          )}
        </Field>
        <section aria-labelledby="fields-heading">
          <h2 id="fields-heading">{t("admin-structure-fields")}</h2>
          <FieldDefinitionEditor
            fields={form.data.fields}
            fieldTypes={field_types}
            errors={form.errors}
            onChange={(fields) => {
              form.set("fields", fields);
            }}
          />
        </section>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t("admin-structure-save")}
          </Button>
          <Link href={structureUrl()}>{t("common-cancel")}</Link>
        </div>
      </form>
      {subtype && <RenameSubtype entityType={entity_type} subtype={subtype} />}
    </>
  );
}

/**
 * Change the machine name. Content, permissions and every role's grants move with the
 * subtype in one step, so it is a separate, explicit action.
 */
function RenameSubtype({ entityType, subtype }: { entityType: string; subtype: Subtype }) {
  const t = useT();
  const form = useAppForm({ new_name: "" });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", structureUrl(entityType, subtype.name, "rename"));
  };
  return (
    <section aria-labelledby="rename-heading" className="form">
      <h2 id="rename-heading">{t("admin-structure-rename")}</h2>
      <p>
        {t("admin-structure-rename-before")} <code>{subtype.name}</code> {t("admin-structure-rename-after")}
      </p>
      <form onSubmit={onSubmit}>
        <Field
          id="new_name"
          label={t("admin-structure-new-name")}
          errors={form.error("new_name")}
          required
          description={t("admin-structure-machine-name-new")}
        >
          {(control) => (
            <TextInput
              {...control}
              className="input--code"
              pattern={MACHINE_NAME_PATTERN}
              value={form.data.new_name}
              onValueChange={(name) => {
                form.set("new_name", name);
              }}
            />
          )}
        </Field>
        <div className="form__actions">
          <Button type="submit" disabled={form.processing || form.data.new_name === ""}>
            {t("admin-structure-rename-button")}
          </Button>
        </div>
      </form>
    </section>
  );
}
