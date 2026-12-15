import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button, ButtonLink } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { Badge } from "../../../components/display";
import { Field } from "../../../components/Field";
import { TextArea, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { toMachineName } from "../../../lib/format";
import { newContentUrl, structureUrl, TERMS_URL, termSetUrl } from "../../../lib/routes";
import type { TermSetSummary, TermsIndexProps } from "../../../types/contract";

function AddTermSet() {
  const form = useAppForm<{ label: string; name: string; description: string }>({ label: "", name: "", description: "" });
  form.transform((data) => ({ ...data, name: data.name.trim() === "" ? toMachineName(data.label) : data.name.trim() }));
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", TERMS_URL);
  };
  return (
    <form className="form" aria-label="Add a term set" onSubmit={onSubmit}>
      <Field id="set-label" label="Name shown" errors={form.error("label")} required>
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
      <Field id="set-name" label="Machine name" description="Lower case letters, digits and underscores; derived from the name when empty. It can be renamed later in Structure." errors={form.error("name")}>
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
      <Field id="set-description" label="Description" errors={form.error("description")}>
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
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={form.processing || form.data.label.trim() === ""}>
          Add term set
        </Button>
      </div>
    </form>
  );
}

/** Term sets: the groups of terms content is filed under. */
export default function TermsIndex({ term_sets, can_administer }: TermsIndexProps) {
  return (
    <>
      <PageHeader title="Terms" description="Term sets group the terms content is filed under (topics, tags, regions). Each set's terms form a tree." />
      <DataTable<TermSetSummary>
        caption="Term sets"
        rows={term_sets}
        rowKey={(row) => row.name}
        empty="There are no term sets yet."
        columns={[
          { key: "label", header: "Term set", rowHeader: true, render: (row) => <Link href={termSetUrl(row.name)}>{row.label}</Link> },
          { key: "name", header: "Machine name", render: (row) => <code>{row.name}</code> },
          { key: "kind", header: "Kind", render: (row) => (row.hierarchical ? <Badge tone="info">Tree</Badge> : <Badge>Flat list</Badge>) },
          { key: "description", header: "Description", render: (row) => row.description },
          {
            key: "actions",
            header: <span className="visually-hidden">Actions</span>,
            className: "table__actions",
            render: (row) => (
              <>
                {row.can_create && <ButtonLink href={newContentUrl("term", row.name)}>Add a term to {row.label}</ButtonLink>}
                {can_administer && <Link href={structureUrl("term", row.name, "edit")}>Fields of {row.label}</Link>}
              </>
            ),
          },
        ]}
      />
      {can_administer && (
        <>
          <h2>Add a term set</h2>
          <AddTermSet />
        </>
      )}
    </>
  );
}
