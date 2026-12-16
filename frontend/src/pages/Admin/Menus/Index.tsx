import { Link, router } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge } from "../../../components/display";
import { Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { MENUS_URL, menuUrl } from "../../../lib/routes";
import type { MenuSummary, MenusIndexProps } from "../../../types/contract";

function CreateMenu() {
  const t = useT();
  const form = useAppForm<{ name: string; label: string }>({ name: "", label: "" });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", MENUS_URL);
  };
  return (
    <form className="filters" aria-label={t("admin-menus-add")} onSubmit={onSubmit}>
      <Field id="menu-label" label={t("admin-menus-name-shown")} errors={form.error("label")} required>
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
        id="menu-name"
        label={t("admin-menus-machine-name")}
        description={t("admin-menus-machine-name-help")}
        errors={form.error("name")}
        required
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
        <Button type="submit" variant="primary" disabled={form.processing}>
          {t("admin-menus-add-button")}
        </Button>
      </div>
    </form>
  );
}

/** The site's navigation menus. */
export default function MenusIndex({ menus }: MenusIndexProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={t("admin-menus-title")} description={t("admin-menus-description")} />
      <h2>{t("admin-menus-add")}</h2>
      <CreateMenu />
      <h2>{t("admin-menus-title")}</h2>
      <DataTable<MenuSummary>
        caption={t("admin-menus-title")}
        rows={menus}
        rowKey={(row) => row.name}
        empty={t("admin-menus-empty")}
        columns={[
          { key: "label", header: t("admin-menus-menu"), rowHeader: true, render: (row) => <Link href={menuUrl(row.name)}>{row.label}</Link> },
          { key: "name", header: t("admin-menus-machine-name"), render: (row) => <code>{row.name}</code> },
          { key: "links", header: t("admin-menus-links"), render: (row) => row.links },
          { key: "built_in", header: t("admin-menus-kind"), render: (row) => (row.built_in ? <Badge tone="info">{t("admin-menus-built-in")}</Badge> : t("admin-menus-custom")) },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (row) =>
              row.built_in ? null : (
                <ConfirmAction
                  label={t("common-delete")}
                  ariaLabel={t("admin-menus-delete", { label: row.label })}
                  title={t("admin-menus-delete-title", { label: row.label })}
                  message={t("admin-menus-delete-message")}
                  onConfirm={() => {
                    router.delete(menuUrl(row.name), { preserveScroll: true });
                  }}
                />
              ),
          },
        ]}
      />
    </>
  );
}
