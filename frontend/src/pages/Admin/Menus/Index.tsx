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
import { MENUS_URL, menuUrl } from "../../../lib/routes";
import type { MenuSummary, MenusIndexProps } from "../../../types/contract";

function CreateMenu() {
  const form = useAppForm<{ name: string; label: string }>({ name: "", label: "" });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", MENUS_URL);
  };
  return (
    <form className="filters" aria-label="Add a menu" onSubmit={onSubmit}>
      <Field id="menu-label" label="Name shown" errors={form.error("label")} required>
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
        label="Machine name"
        description="Lower case letters, digits, underscores and hyphens. It cannot be changed later."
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
          Add menu
        </Button>
      </div>
    </form>
  );
}

/** The site's navigation menus. */
export default function MenusIndex({ menus }: MenusIndexProps) {
  return (
    <>
      <PageHeader title="Menus" description="Navigation shown on the public site. The main menu is in the header, the footer menu in the footer." />
      <h2>Add a menu</h2>
      <CreateMenu />
      <h2>Menus</h2>
      <DataTable<MenuSummary>
        caption="Menus"
        rows={menus}
        rowKey={(row) => row.name}
        empty="There are no menus."
        columns={[
          { key: "label", header: "Menu", rowHeader: true, render: (row) => <Link href={menuUrl(row.name)}>{row.label}</Link> },
          { key: "name", header: "Machine name", render: (row) => <code>{row.name}</code> },
          { key: "links", header: "Links", render: (row) => row.links },
          { key: "built_in", header: "Kind", render: (row) => (row.built_in ? <Badge tone="info">Built in</Badge> : "Custom") },
          {
            key: "actions",
            header: <span className="visually-hidden">Actions</span>,
            className: "table__actions",
            render: (row) =>
              row.built_in ? null : (
                <ConfirmAction
                  label="Delete"
                  ariaLabel={`Delete the menu ${row.label}`}
                  title={`Delete the menu ${row.label}?`}
                  message="The menu and all its links are deleted for good."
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
