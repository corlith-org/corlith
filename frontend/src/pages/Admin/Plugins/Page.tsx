import { Notice } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { PluginDocument } from "../../../components/PluginDocument";
import { ReferencePicker } from "../../../components/ReferencePicker";
import { useT } from "../../../hooks/useMessages";
import type { PluginPageProps } from "../../../types/contract";

export default function PluginPage({ plugin, document }: PluginPageProps) {
  const t = useT();
  const untrusted: unknown = document.title;
  const title = typeof untrusted === "string" && untrusted !== "" ? untrusted : plugin.name;
  return (
    <>
      <PageHeader title={title} description={t("admin-plugins-page-description", { name: plugin.name })} />
      <Notice level="info" title={t("admin-plugins-page-origin-title")} className="plugin-page__origin">
        {t("admin-plugins-page-origin-body", { name: plugin.name })}
      </Notice>
      <section className="plugin-page" aria-label={t("admin-plugins-page-aria", { name: plugin.name })}>
        <PluginDocument pluginId={plugin.id} document={document} admin itemPicker={ReferencePicker} />
      </section>
    </>
  );
}
