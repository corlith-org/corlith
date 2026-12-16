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
import { useT } from "../../../hooks/useMessages";
import { humanize, toMachineName } from "../../../lib/format";
import { entryFormUrl, presentationUrl, structureUrl } from "../../../lib/routes";
import type { DisplayDocumentRef, DisplayIndexProps } from "../../../types/contract";

const BUILT_IN = ["full", "summary", "default"];

type Kind = "presentation" | "entry_form";

/** Add a presentation or an entry form: a label, its machine name, then the editor. */
function AddDocument({ entityType, subtype }: { entityType: string; subtype: string }) {
  const t = useT();
  const form = useAppForm<{ kind: Kind; label: string; name: string }>({ kind: "presentation", label: "", name: "" });
  const url = (data: { kind: Kind; name: string }) =>
    data.kind === "presentation" ? presentationUrl(entityType, subtype, data.name) : entryFormUrl(entityType, subtype, data.name);
  form.transform((data) => ({ label: data.label, components: [], hidden: [], sections: [] }));
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", url({ kind: form.data.kind, name: form.data.name.trim() === "" ? toMachineName(form.data.label) : form.data.name.trim() }));
  };
  return (
    <form className="filters" aria-label={t("admin-display-add-label")} onSubmit={onSubmit}>
      <Field id="document-kind" label={t("admin-display-kind")}>
        {(control) => (
          <Select
            {...control}
            value={form.data.kind}
            options={[
              { value: "presentation", label: t("admin-display-kind-presentation") },
              { value: "entry_form", label: t("admin-display-kind-entry-form") },
            ]}
            onValueChange={(kind) => {
              form.set("kind", kind === "entry_form" ? "entry_form" : "presentation");
            }}
          />
        )}
      </Field>
      <Field id="document-label" label={t("admin-display-name-shown")} errors={form.error("label")} required>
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
        label={t("admin-display-machine-name")}
        description={t("admin-display-machine-name-help")}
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
          {t("common-add")}
        </Button>
      </div>
    </form>
  );
}

/** A content type's presentations (how its items are shown) and entry forms (how they are edited). */
export default function DisplayIndex({ subtype, presentations, entry_forms, max_documents }: DisplayIndexProps) {
  const t = useT();
  const table = (kind: Kind, rows: DisplayDocumentRef[]) => {
    const url = (name: string) => (kind === "presentation" ? presentationUrl(subtype.entity_type, subtype.name, name) : entryFormUrl(subtype.entity_type, subtype.name, name));
    return (
      <DataTable<DisplayDocumentRef>
        caption={kind === "presentation" ? t("admin-display-presentations") : t("admin-display-entry-forms")}
        rows={rows}
        rowKey={(row) => row.name}
        empty={t("admin-display-none-empty")}
        columns={[
          { key: "name", header: t("admin-display-name"), rowHeader: true, render: (row) => <Link href={url(row.name)}>{humanize(row.name)}</Link> },
          { key: "machine", header: t("admin-display-machine-name"), render: (row) => <code>{row.name}</code> },
          {
            key: "state",
            header: t("admin-display-state"),
            render: (row) =>
              BUILT_IN.includes(row.name) ? (
                row.customised ? <Badge tone="info">{t("admin-display-built-in-changed")}</Badge> : <Badge>{t("admin-display-built-in-default")}</Badge>
              ) : (
                <Badge tone="info">{t("admin-display-custom")}</Badge>
              ),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (row) =>
              row.customised ? (
                <ConfirmAction
                  label={BUILT_IN.includes(row.name) ? t("admin-display-reset") : t("common-delete")}
                  ariaLabel={
                    BUILT_IN.includes(row.name)
                      ? t("admin-display-reset-aria", { kind, name: humanize(row.name) })
                      : t("admin-display-delete-aria", { kind, name: humanize(row.name) })
                  }
                  title={
                    BUILT_IN.includes(row.name)
                      ? t("admin-display-reset-title", { kind, name: humanize(row.name) })
                      : t("admin-display-delete-title", { kind, name: humanize(row.name) })
                  }
                  message={BUILT_IN.includes(row.name) ? t("admin-display-reset-message") : t("admin-display-delete-message")}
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
        title={t("admin-display-title", { label: subtype.label })}
        description={t("admin-display-description", { max: max_documents })}
        actions={<Link href={structureUrl(subtype.entity_type, subtype.name, "edit")}>{t("admin-display-fields")}</Link>}
      />
      <h2>{t("admin-display-presentations")}</h2>
      {table("presentation", presentations)}
      <h2>{t("admin-display-entry-forms")}</h2>
      {table("entry_form", entry_forms)}
      <h2>{t("admin-display-add-one")}</h2>
      <AddDocument entityType={subtype.entity_type} subtype={subtype.name} />
    </>
  );
}
