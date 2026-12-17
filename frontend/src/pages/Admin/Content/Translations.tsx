import { Link, router } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, PublishedBadge, Time } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { useT } from "../../../hooks/useMessages";
import { contentUrl, newTranslationUrl } from "../../../lib/routes";
import type { ContentTranslationsProps, TranslationLanguageRow } from "../../../types/contract";

/** An item's languages: its original, its translations, and the ones that can be added. */
export default function ContentTranslations({ entity_type, item, languages }: ContentTranslationsProps) {
  const t = useT();
  const remove = (row: TranslationLanguageRow) => {
    if (row.translation !== null) {
      router.delete(contentUrl(entity_type, row.translation.id));
    }
  };
  return (
    <>
      <PageHeader
        title={t("admin-content-translations-title", { title: item.title })}
        actions={
          <>
            <Link href={contentUrl(entity_type, item.id, "edit")}>{t("admin-content-edit-original")}</Link>
            <Link href={contentUrl(entity_type)}>{t("admin-content-back")}</Link>
          </>
        }
      />
      <DataTable<TranslationLanguageRow>
        caption={t("admin-content-languages")}
        rows={languages}
        rowKey={(row) => row.code}
        empty={t("admin-content-languages-empty")}
        columns={[
          {
            key: "language",
            header: t("admin-content-language"),
            rowHeader: true,
            render: (row) => (
              <>
                {row.name} <code>{row.code}</code>
                {!row.enabled && <Badge tone="neutral">{t("admin-content-disabled")}</Badge>}
              </>
            ),
          },
          {
            key: "version",
            header: t("admin-content-version"),
            render: (row) => {
              if (row.original) {
                return <Badge tone="info">{t("admin-content-original")}</Badge>;
              }
              if (row.translation === null) {
                return t("admin-content-not-translated");
              }
              return (
                <span lang={row.code}>
                  {row.translation.title} <PublishedBadge published={row.translation.published} />
                  {row.translation.outdated && <Badge tone="warning">{t("admin-content-outdated")}</Badge>}
                </span>
              );
            },
          },
          {
            key: "source",
            header: t("admin-content-translated-from"),
            render: (row) => row.translation?.source_language ?? "",
          },
          {
            key: "updated",
            header: t("admin-content-updated"),
            render: (row) => (row.translation === null ? "" : <Time value={row.translation.updated_at} />),
          },
          {
            key: "actions",
            header: t("common-actions"),
            render: (row) => {
              if (row.original) {
                return <Link href={contentUrl(entity_type, item.id, "edit")}>{t("common-edit")}</Link>;
              }
              if (row.translation === null) {
                return row.can_add ? <Link href={newTranslationUrl(entity_type, item.id, row.code)}>{t("common-add")}</Link> : "";
              }
              return (
                <span className="table__actions">
                  {row.translation.can_edit && <Link href={contentUrl(entity_type, row.translation.id, "edit")}>{t("common-edit")}</Link>}
                  {row.translation.can_delete && (
                    <ConfirmAction
                      label={t("common-delete")}
                      ariaLabel={t("admin-content-delete-translation-aria", { language: row.name })}
                      title={t("admin-content-delete-translation-title", { language: row.name })}
                      message={t("admin-content-delete-translation-message")}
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
