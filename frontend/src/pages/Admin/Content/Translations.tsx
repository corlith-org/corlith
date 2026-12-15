import { Link, router } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, PublishedBadge, Time } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { contentUrl, newTranslationUrl } from "../../../lib/routes";
import type { ContentTranslationsProps, TranslationLanguageRow } from "../../../types/contract";

/** An item's languages: its original, its translations, and the ones that can be added. */
export default function ContentTranslations({ entity_type, item, languages }: ContentTranslationsProps) {
  const remove = (row: TranslationLanguageRow) => {
    if (row.translation !== null) {
      router.delete(contentUrl(entity_type, row.translation.id));
    }
  };
  return (
    <>
      <PageHeader
        title={`Translations of “${item.title}”`}
        actions={
          <>
            <Link href={contentUrl(entity_type, item.id, "edit")}>Edit the original</Link>
            <Link href={contentUrl(entity_type)}>Back to the list</Link>
          </>
        }
      />
      <DataTable<TranslationLanguageRow>
        caption="Languages"
        rows={languages}
        rowKey={(row) => row.code}
        empty="No languages are configured."
        columns={[
          {
            key: "language",
            header: "Language",
            rowHeader: true,
            render: (row) => (
              <>
                {row.name} <code>{row.code}</code>
                {!row.enabled && <Badge tone="neutral">disabled</Badge>}
              </>
            ),
          },
          {
            key: "version",
            header: "Version",
            render: (row) => {
              if (row.original) {
                return <Badge tone="info">original</Badge>;
              }
              if (row.translation === null) {
                return "Not translated";
              }
              return (
                <span lang={row.code}>
                  {row.translation.title} <PublishedBadge published={row.translation.published} />
                  {row.translation.outdated && <Badge tone="warning">outdated</Badge>}
                </span>
              );
            },
          },
          {
            key: "source",
            header: "Translated from",
            render: (row) => row.translation?.source_langcode ?? "",
          },
          {
            key: "updated",
            header: "Updated",
            render: (row) => (row.translation === null ? "" : <Time value={row.translation.updated_at} />),
          },
          {
            key: "actions",
            header: "Actions",
            render: (row) => {
              if (row.original) {
                return <Link href={contentUrl(entity_type, item.id, "edit")}>Edit</Link>;
              }
              if (row.translation === null) {
                return row.can_add ? <Link href={newTranslationUrl(entity_type, item.id, row.code)}>Add</Link> : "";
              }
              return (
                <span className="table__actions">
                  {row.translation.can_edit && <Link href={contentUrl(entity_type, row.translation.id, "edit")}>Edit</Link>}
                  {row.translation.can_delete && (
                    <ConfirmAction
                      label="Delete"
                      ariaLabel={`Delete the ${row.name} translation`}
                      title={`Delete the ${row.name} translation?`}
                      message="The original and the other translations stay."
                      onConfirm={() => {
                        remove(row);
                      }}
                    />
                  )}
                </span>
              );
            },
          },
        ]}
      />
    </>
  );
}
