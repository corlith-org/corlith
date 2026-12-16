import { Link } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { Badge } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { useT } from "../../../hooks/useMessages";
import { textFormatUrl } from "../../../lib/routes";
import type { TextFormatRow, TextFormatsIndexProps } from "../../../types/contract";

/** The text formats: what each keeps, and who may write in it. */
export default function TextFormatsIndex({ formats }: TextFormatsIndexProps) {
  const t = useT();
  return (
    <>
      <PageHeader
        title={t("admin-formats-title")}
        description={t("admin-formats-description")}
      />
      <DataTable<TextFormatRow>
        caption={t("admin-formats-title")}
        rows={formats}
        rowKey={(row) => row.name}
        empty={t("admin-formats-empty")}
        columns={[
          {
            key: "label",
            header: t("admin-formats-format"),
            rowHeader: true,
            render: (row) => <Link href={textFormatUrl(row.name)}>{row.label}</Link>,
          },
          { key: "name", header: t("admin-formats-machine-name"), render: (row) => <code>{row.name}</code> },
          {
            key: "keeps",
            header: t("admin-formats-keeps"),
            render: (row) => (
              <>
                {t("admin-formats-elements", { count: row.elements })}{" "}
                {row.restricted && <Badge tone="warning">{t("admin-formats-more-than-basic")}</Badge>}
              </>
            ),
          },
          {
            key: "filters",
            header: t("admin-formats-filters"),
            render: (row) => row.filters.map((filter) => filter.filter).join(", ") || t("common-none"),
          },
          {
            key: "roles",
            header: t("admin-formats-who"),
            render: (row) => (row.roles.length === 0 ? t("admin-formats-admins-only") : row.roles.join(", ")),
          },
          { key: "version", header: t("admin-formats-version"), render: (row) => row.version },
        ]}
      />
    </>
  );
}
