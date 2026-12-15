import { Link, router } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge } from "../../../components/display";
import { Field } from "../../../components/Field";
import { Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { humanize, toMachineName } from "../../../lib/format";
import { entryFormUrl, presentationUrl, structureUrl } from "../../../lib/routes";
import type { DisplayDocumentRef, DisplayIndexProps } from "../../../types/contract";

const BUILT_IN = ["full", "summary", "default"];

type Kind = "presentation" | "entry_form";

/** Add a presentation or an entry form: a label, its machine name, then the editor. */
function AddDocument({ entityType, bundle }: { entityType: string; bundle: string }) {
  const form = useAppForm<{ kind: Kind; label: string; name: string }>({ kind: "presentation", label: "", name: "" });
  const url = (data: { kind: Kind; name: string }) =>
    data.kind === "presentation" ? presentationUrl(entityType, bundle, data.name) : entryFormUrl(entityType, bundle, data.name);
  form.transform((data) => ({ label: data.label, components: [], hidden: [], sections: [] }));
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", url({ kind: form.data.kind, name: form.data.name.trim() === "" ? toMachineName(form.data.label) : form.data.name.trim() }));
  };
  return (
    <form className="filters" aria-label="Add a presentation or entry form" onSubmit={onSubmit}>
      <Field id="document-kind" label="Kind">
        {(control) => (
          <Select
            {...control}
            value={form.data.kind}
            options={[
              { value: "presentation", label: "Presentation (how items are shown)" },
              { value: "entry_form", label: "Entry form (how items are edited)" },
            ]}
            onValueChange={(kind) => {
              form.set("kind", kind === "entry_form" ? "entry_form" : "presentation");
            }}
          />
        )}
      </Field>
      <Field id="document-label" label="Name shown" errors={form.error("label")} required>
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
      <Field
        id="document-name"
        label="Machine name"
        description="Lower case letters, digits and underscores; derived from the name when empty."
        errors={form.error("name")}
      >
        {(control) => (
          <TextInput
            {...control}
            value={form.data.name}
            onValueChange={(name) => {
              form.set("name", name);
            }}
          />
        )}
      </Field>
      <div className="filters__actions">
        <Button type="submit" variant="primary" disabled={form.processing || form.data.label.trim() === ""}>
          Add
        </Button>
      </div>
    </form>
  );
}

/** A content type's presentations (how its items are shown) and entry forms (how they are edited). */
export default function DisplayIndex({ bundle, presentations, entry_forms, max_documents }: DisplayIndexProps) {
  const table = (kind: Kind, rows: DisplayDocumentRef[]) => {
    const url = (name: string) => (kind === "presentation" ? presentationUrl(bundle.entity_type, bundle.name, name) : entryFormUrl(bundle.entity_type, bundle.name, name));
    const noun = kind === "presentation" ? "presentation" : "entry form";
    return (
      <DataTable<DisplayDocumentRef>
        caption={kind === "presentation" ? "Presentations" : "Entry forms"}
        rows={rows}
        rowKey={(row) => row.name}
        empty="None."
        columns={[
          { key: "name", header: "Name", rowHeader: true, render: (row) => <Link href={url(row.name)}>{humanize(row.name)}</Link> },
          { key: "machine", header: "Machine name", render: (row) => <code>{row.name}</code> },
          {
            key: "state",
            header: "State",
            render: (row) =>
              BUILT_IN.includes(row.name) ? (
                row.customised ? <Badge tone="info">Built in, changed</Badge> : <Badge>Built in, default</Badge>
              ) : (
                <Badge tone="info">Custom</Badge>
              ),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">Actions</span>,
            className: "table__actions",
            render: (row) =>
              row.customised ? (
                <ConfirmAction
                  label={BUILT_IN.includes(row.name) ? "Reset" : "Delete"}
                  ariaLabel={`${BUILT_IN.includes(row.name) ? "Reset" : "Delete"} the ${noun} ${humanize(row.name)}`}
                  title={BUILT_IN.includes(row.name) ? `Reset the ${noun} ${humanize(row.name)}?` : `Delete the ${noun} ${humanize(row.name)}?`}
                  message={BUILT_IN.includes(row.name) ? "It goes back to showing every field with its default." : "It is deleted for good."}
                  onConfirm={() => {
                    router.delete(url(row.name), { preserveScroll: true });
                  }}
                />
              ) : null,
          },
        ]}
      />
    );
  };
  return (
    <>
      <PageHeader
        title={`Display of ${bundle.label}`}
        description={`How items of this content type are shown and edited (up to ${String(max_documents)} of each).`}
        actions={<Link href={structureUrl(bundle.entity_type, bundle.name, "edit")}>Fields</Link>}
      />
      <h2>Presentations</h2>
      {table("presentation", presentations)}
      <h2>Entry forms</h2>
      {table("entry_form", entry_forms)}
      <h2>Add one</h2>
      <AddDocument entityType={bundle.entity_type} bundle={bundle.name} />
    </>
  );
}
