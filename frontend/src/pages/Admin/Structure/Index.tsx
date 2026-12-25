import { Link, router } from "@inertiajs/react";
import { Button, ButtonLink } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { PageHeader } from "../../../components/PageHeader";
import { useT } from "../../../hooks/useMessages";
import { ADD_DESIGNED_PAGE_URL, displayUrl, structureUrl } from "../../../lib/routes";
import type { Subtype, StructureIndexProps } from "../../../types/contract";

/** Whether items of `type` can be made in the designer. */
const isDesignable = (type: Subtype) => type.name === "designed_page" || type.fields.some((field) => field.field_type === "composition" && field.settings.design === true);

export default function StructureIndex({ entity_types }: StructureIndexProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={t("admin-structure-title")} description={t("admin-structure-description-page")} />
      {entity_types.map((type) => (
        <section key={type.name} className="section" aria-labelledby={`type-${type.name}`}>
          <div className="section__header">
            <h2 id={`type-${type.name}`}>{type.label}</h2>
            {/* The visible text is the whole name (WCAG 2.5.3: label in name). */}
            <ButtonLink href={structureUrl(type.name, "new")}>{t("admin-structure-add-subtype", { type: type.label })}</ButtonLink>
          </div>
          {type.name === "content" && !type.subtypes.some(isDesignable) && (
            <div className="designed-field__way">
              <Button
                aria-describedby="designed-page-help"
                onClick={() => {
                  router.post(ADD_DESIGNED_PAGE_URL, {}, { preserveScroll: true });
                }}
              >
                {t("admin-structure-add-designed-page")}
              </Button>
              <p id="designed-page-help" className="field__description">{t("admin-structure-add-designed-page-help")}</p>
            </div>
          )}
          <DataTable<Subtype>
            caption={t("admin-structure-caption", { type: type.label })}
            rows={type.subtypes}
            rowKey={(row) => row.name}
            empty={t("admin-structure-empty", { type: type.label })}
            columns={[
              {
                key: "label",
                header: t("admin-structure-name"),
                rowHeader: true,
                render: (row) => <Link href={structureUrl(type.name, row.name, "edit")}>{row.label}</Link>,
              },
              { key: "name", header: t("admin-structure-key"), render: (row) => <code>{row.name}</code> },
              { key: "fields", header: t("admin-structure-fields"), render: (row) => row.fields.length },
              { key: "description", header: t("admin-structure-description"), render: (row) => row.description },
              {
                key: "actions",
                header: <span className="visually-hidden">{t("common-actions")}</span>,
                className: "table__actions",
                render: (row) => (
                  <>
                    <Link href={displayUrl(type.name, row.name)}>{t("admin-structure-display-of", { label: row.label })}</Link>
                    <ConfirmAction
                      label={t("common-delete")}
                      ariaLabel={t("admin-structure-delete", { label: row.label })}
                      title={t("admin-structure-delete-title", { label: row.label })}
                      message={t("admin-structure-delete-message")}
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
