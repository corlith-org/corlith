import { Link, router } from "@inertiajs/react";
import { ButtonLink } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { PageHeader } from "../../../components/PageHeader";
import { displayUrl, structureUrl } from "../../../lib/routes";
import type { Bundle, StructureIndexProps } from "../../../types/contract";

export default function StructureIndex({ entity_types }: StructureIndexProps) {
  return (
    <>
      <PageHeader title="Structure" description="Entity types, their bundles and fields." />
      {entity_types.map((type) => (
        <section key={type.name} className="section" aria-labelledby={`type-${type.name}`}>
          <div className="section__header">
            <h2 id={`type-${type.name}`}>{type.label}</h2>
            {/* The visible text is the whole name (WCAG 2.5.3: label in name). */}
            <ButtonLink href={structureUrl(type.name, "new")}>Add {type.label} bundle</ButtonLink>
          </div>
          <DataTable<Bundle>
            caption={`${type.label} bundles`}
            rows={type.bundles}
            rowKey={(row) => row.name}
            empty={`No ${type.label} bundles yet.`}
            columns={[
              {
                key: "label",
                header: "Name",
                rowHeader: true,
                render: (row) => <Link href={structureUrl(type.name, row.name, "edit")}>{row.label}</Link>,
              },
              { key: "name", header: "Machine name", render: (row) => <code>{row.name}</code> },
              { key: "fields", header: "Fields", render: (row) => row.fields.length },
              { key: "description", header: "Description", render: (row) => row.description },
              {
                key: "actions",
                header: <span className="visually-hidden">Actions</span>,
                className: "table__actions",
                render: (row) => (
                  <>
                    <Link href={displayUrl(type.name, row.name)}>Display of {row.label}</Link>
                    <ConfirmAction
                      label="Delete"
                      ariaLabel={`Delete ${row.label}`}
                      title={`Delete the ${row.label} bundle?`}
                      message="The bundle and its field definitions will be deleted. This cannot be undone."
                      onConfirm={() => {
                        router.delete(structureUrl(type.name, row.name), { preserveScroll: true });
                      }}
                    />
                  </>
                ),
              },
            ]}
          />
        </section>
      ))}
    </>
  );
}
