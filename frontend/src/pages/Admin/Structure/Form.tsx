import { Link } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Field } from "../../../components/Field";
import { FieldDefinitionEditor } from "../../../components/FieldDefinitionEditor";
import { TextArea, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { cleanSettings, toEditable, type EditableField } from "../../../lib/field-settings";
import { humanize, MACHINE_NAME_PATTERN, toMachineName } from "../../../lib/format";
import { structureUrl } from "../../../lib/routes";
import type { Bundle, StructureFormProps } from "../../../types/contract";

interface BundleFormData {
  entity_type: string;
  name: string;
  label: string;
  description: string;
  fields: EditableField[];
}

export default function StructureForm({ entity_type, bundle, field_types }: StructureFormProps) {
  const form = useAppForm<BundleFormData>({
    entity_type,
    name: bundle?.name ?? "",
    label: bundle?.label ?? "",
    description: bundle?.description ?? "",
    fields: (bundle?.fields ?? []).map(toEditable),
  });
  // A new bundle's machine name follows its label until edited by hand.
  const [nameEdited, setNameEdited] = useState(bundle !== null);
  form.transform(
    (data): Bundle => ({ ...data, fields: data.fields.map((field) => ({ ...field, settings: cleanSettings(field) })) }),
  );
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (bundle) {
      form.submit("put", structureUrl(entity_type, bundle.name));
    } else {
      form.submit("post", structureUrl(entity_type));
    }
  };
  return (
    <>
      <PageHeader title={bundle ? `Edit ${bundle.label}` : `Add ${humanize(entity_type)} bundle`} />
      <form className="form" onSubmit={onSubmit}>
        <Field id="label" label="Name" errors={form.error("label")} required>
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
          label="Machine name"
          errors={form.error("name")}
          required
          description={bundle ? "Change it with Rename below." : "Lowercase letters, digits and underscores."}
        >
          {(control) => (
            <TextInput
              {...control}
              className="input--code"
              pattern={MACHINE_NAME_PATTERN}
              readOnly={bundle !== null}
              value={form.data.name}
              onValueChange={(name) => {
                setNameEdited(true);
                form.set("name", name);
              }}
            />
          )}
        </Field>
        <Field id="description" label="Description" errors={form.error("description")}>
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
          <h2 id="fields-heading">Fields</h2>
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
            Save bundle
          </Button>
          <Link href={structureUrl()}>Cancel</Link>
        </div>
      </form>
      {bundle && <RenameBundle entityType={entity_type} bundle={bundle} />}
    </>
  );
}

/**
 * Change the machine name. Content, permissions and every role's grants move with the
 * bundle in one step, so it is a separate, explicit action.
 */
function RenameBundle({ entityType, bundle }: { entityType: string; bundle: Bundle }) {
  const form = useAppForm({ new_name: "" });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", structureUrl(entityType, bundle.name, "rename"));
  };
  return (
    <section aria-labelledby="rename-heading" className="form">
      <h2 id="rename-heading">Rename</h2>
      <p>
        Gives <code>{bundle.name}</code> a new machine name. Its content, its permissions and every role&rsquo;s grants
        of them move with it; reference fields that target it are updated.
      </p>
      <form onSubmit={onSubmit}>
        <Field
          id="new_name"
          label="New machine name"
          errors={form.error("new_name")}
          required
          description="Lowercase letters, digits and underscores."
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
            Rename bundle
          </Button>
        </div>
      </form>
    </section>
  );
}
