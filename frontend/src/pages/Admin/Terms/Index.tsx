import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button, ButtonLink } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { Badge } from "../../../components/display";
import { Field } from "../../../components/Field";
import { TextArea, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { toMachineName } from "../../../lib/format";
import { newContentUrl, structureUrl, TERMS_URL, termSetUrl } from "../../../lib/routes";
import type { TermSetSummary, TermsIndexProps } from "../../../types/contract";

function AddTermSet() {
  const t = useT();
  const form = useAppForm<{ label: string; name: string; description: string }>({ label: "", name: "", description: "" });
  form.transform((data) => ({ ...data, name: data.name.trim() === "" ? toMachineName(data.label) : data.name.trim() }));
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", TERMS_URL);
  };
  return (
    <form className="form" aria-label={t("admin-terms-add-set")} onSubmit={onSubmit}>
      <Field id="set-label" label={t("admin-terms-name-shown")} errors={form.error("label")} required>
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
      <Field id="set-name" label={t("admin-terms-machine-name")} description={t("admin-terms-machine-name-help")} errors={form.error("name")}>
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
      <Field id="set-description" label={t("admin-terms-description")} errors={form.error("description")}>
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
          {t("admin-terms-add-set-button")}
        </Button>
      </div>
    </form>
  );
}

/** Term sets: the groups of terms content is filed under. */
export default function TermsIndex({ term_sets, can_administer }: TermsIndexProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={t("admin-terms-title")} description={t("admin-terms-page-description")} />
      <DataTable<TermSetSummary>
        caption={t("admin-terms-sets")}
        rows={term_sets}
        rowKey={(row) => row.name}
        empty={t("admin-terms-empty")}
        columns={[
          { key: "label", header: t("admin-terms-set"), rowHeader: true, render: (row) => <Link href={termSetUrl(row.name)}>{row.label}</Link> },
          { key: "name", header: t("admin-terms-machine-name"), render: (row) => <code>{row.name}</code> },
          { key: "kind", header: t("admin-terms-kind"), render: (row) => (row.hierarchical ? <Badge tone="info">{t("admin-terms-tree")}</Badge> : <Badge>{t("admin-terms-flat")}</Badge>) },
          { key: "description", header: t("admin-terms-description"), render: (row) => row.description },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (row) => (
              <>
                {row.can_create && <ButtonLink href={newContentUrl("term", row.name)}>{t("admin-terms-add-term", { label: row.label })}</ButtonLink>}
                {can_administer && <Link href={structureUrl("term", row.name, "edit")}>{t("admin-terms-fields-of", { label: row.label })}</Link>}
              </>
            ),
          },
        ]}
      />
      {can_administer && (
        <>
          <h2>{t("admin-terms-add-set")}</h2>
          <AddTermSet />
        </>
      )}
    </>
  );
}
