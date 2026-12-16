import { Link } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { PageHeader } from "../../../components/PageHeader";
import { useT } from "../../../hooks/useMessages";
import { contentUrl } from "../../../lib/routes";
import type { ContentReferencesProps, ReferrerView } from "../../../types/contract";

/** What references an item: why deleting it can be refused (`on_delete: restrict`). */
export default function ContentReferences({ entity, referrers, hidden }: ContentReferencesProps) {
  const t = useT();
  return (
    <>
      <PageHeader
        title={t("admin-content-references-title", { title: entity.title })}
        actions={<Link href={contentUrl(entity.entity_type)}>{t("admin-content-back")}</Link>}
      />
      <p>
        {t("admin-content-references-before")} <strong>{entity.title}</strong>.{" "}
        {t("admin-content-references-after")}
      </p>
      <DataTable<ReferrerView>
        caption={t("admin-content-references-caption")}
        rows={referrers}
        rowKey={(row) => `${row.id}-${row.field}`}
        empty={hidden > 0 ? t("admin-content-references-none-visible") : t("admin-content-references-none")}
        columns={[
          {
            key: "title",
            header: t("admin-content-item"),
            rowHeader: true,
            render: (row) => (row.edit_url === null ? row.title : <Link href={row.edit_url}>{row.title}</Link>),
          },
          { key: "subtype", header: t("common-type"), render: (row) => `${row.entity_type} / ${row.subtype}` },
          { key: "field", header: t("admin-content-field"), render: (row) => <code>{row.field}</code> },
        ]}
      />
      {hidden > 0 && (
        <p role="note">
          {t("admin-content-references-hidden", { count: hidden })}
        </p>
      )}
    </>
  );
}
