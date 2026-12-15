import { Link } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { Badge } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { textFormatUrl } from "../../../lib/routes";
import type { TextFormatRow, TextFormatsIndexProps } from "../../../types/contract";

/** The text formats: what each keeps, and who may write in it. */
export default function TextFormatsIndex({ formats }: TextFormatsIndexProps) {
  return (
    <>
      <PageHeader
        title="Text formats"
        description="A text format decides what an author's text becomes: which markup is kept, which is removed. Everything else is removed by the sanitiser, whatever the format."
      />
      <DataTable<TextFormatRow>
        caption="Text formats"
        rows={formats}
        rowKey={(row) => row.name}
        empty="No text formats."
        columns={[
          {
            key: "label",
            header: "Format",
            rowHeader: true,
            render: (row) => <Link href={textFormatUrl(row.name)}>{row.label}</Link>,
          },
          { key: "name", header: "Machine name", render: (row) => <code>{row.name}</code> },
          {
            key: "keeps",
            header: "Keeps",
            render: (row) => (
              <>
                {row.elements} element{row.elements === 1 ? "" : "s"}{" "}
                {row.restricted && <Badge tone="warning">More than basic HTML</Badge>}
              </>
            ),
          },
          {
            key: "filters",
            header: "Filters",
            render: (row) => row.filters.map((filter) => filter.filter).join(", ") || "None",
          },
          {
            key: "roles",
            header: "Who may use it",
            render: (row) => (row.roles.length === 0 ? "Administrators only" : row.roles.join(", ")),
          },
          { key: "version", header: "Version", render: (row) => row.version },
        ]}
      />
    </>
  );
}
