import { Breadcrumbs } from "../../components/Breadcrumbs";
import { PageHead } from "../../components/PageHead";
import { PluginDocument } from "../../components/PluginDocument";
import type { SitePluginProps } from "../../types/contract";

/** A plugin's page, in the site's theme like every other. */
export default function Plugin({ plugin, document, layout }: SitePluginProps) {
  const untrusted: unknown = document.title;
  const title = typeof untrusted === "string" && untrusted !== "" ? untrusted : plugin.name;
  return (
    <>
      <PageHead layout={layout} fallback={{ title, description: "", ogTitle: title, ogType: "website" }} />
      <Breadcrumbs crumbs={layout.breadcrumbs} />
      <article className="plugin-document" data-plugin={plugin.id}>
        <h1>{title}</h1>
        <PluginDocument pluginId={plugin.id} document={document} />
      </article>
    </>
  );
}
