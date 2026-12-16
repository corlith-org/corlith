import { Link } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { PageHeader } from "../../../components/PageHeader";
import { useT } from "../../../hooks/useMessages";
import { configTranslationUrl } from "../../../lib/routes";
import type { ConfigTranslationDocument, ConfigTranslationIndexProps } from "../../../types/contract";
import { LanguageChooser, familyMessage } from "./shared";

/**
 * The configuration documents with translatable text (labels, titles, help texts, text pieces), each
 * with how much of it is translated into the chosen language and a link to translate it.
 */
export default function ConfigTranslationIndex({ target: language, languages, source, documents }: ConfigTranslationIndexProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={t("admin-config-translation-title")} description={t("admin-config-translation-description", { source: source.name })} />
      <LanguageChooser language={language} languages={languages} />
      <DataTable<ConfigTranslationDocument>
        caption={t("admin-config-translation-documents", { language: language.name })}
        rows={documents}
        rowKey={(row) => row.name}
        empty={t("admin-config-translation-no-documents")}
        columns={[
          {
            key: "title",
            header: t("admin-config-translation-document"),
            rowHeader: true,
            render: (row) => (
              <>
                <span lang={source.code} dir={source.dir}>
                  {row.title}
                </span>{" "}
                <code>{row.name}</code>
              </>
            ),
          },
          { key: "family", header: t("admin-config-translation-kind"), render: (row) => t(familyMessage(row.family)) },
          {
            key: "translated",
            header: t("admin-config-translation-progress"),
            render: (row) => t("admin-config-translation-count", { translated: row.translated, texts: row.texts }),
          },
          {
            key: "actions",
            header: t("admin-config-translation-actions"),
            render: (row) => (
              <Link href={configTranslationUrl(row.name, language.code)} aria-label={t("admin-config-translation-translate-named", { title: row.title, language: language.name })}>
                {t("admin-config-translation-translate")}
              </Link>
            ),
          },
        ]}
      />
    </>
  );
}
