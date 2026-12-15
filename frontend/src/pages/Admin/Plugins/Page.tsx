import { Notice } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { UiDocumentView } from "../../../components/UiDocumentView";
import type { PluginPageProps } from "../../../types/contract";

export default function PluginPage({ plugin, document }: PluginPageProps) {
  const untrusted: unknown = document.title;
  const title = typeof untrusted === "string" && untrusted !== "" ? untrusted : plugin.name;
  return (
    <>
      <PageHeader title={title} description={`Provided by the ${plugin.name} plugin.`} />
      <Notice level="info" title="Third-party content" className="plugin-page__origin">
        Everything below comes from the {plugin.name} plugin, not from this site. Never enter a password or other secret
        here.
      </Notice>
      <section className="plugin-page" aria-label={`Content from the ${plugin.name} plugin`}>
        <UiDocumentView pluginId={plugin.id} document={document} />
      </section>
    </>
  );
}
