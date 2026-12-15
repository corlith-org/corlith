import { Link, router, usePoll } from "@inertiajs/react";
import { Breadcrumbs } from "../../components/Breadcrumbs";
import { Notice, Time } from "../../components/display";
import { PageHead } from "../../components/PageHead";
import { RenderTreeView } from "../../components/RenderTree";
import { Select } from "../../components/inputs";
import { humanize } from "../../lib/format";
import type { SitePreviewProps } from "../../types/contract";

/** How often the preview reloads the working copy while it is open. */
export const PREVIEW_POLL_MS = 4000;

/**
 * An unsaved working copy as the public page shows it, for its author only: the same render
 * tree, text, media and layout as `Site/Entity`, marked as a preview, reloaded while open so it
 * follows the editor. The server answers it `no-store` and `noindex`.
 */
export default function SitePreview({ bundle, entity, display, markup, urls, media, layout, preview }: SitePreviewProps) {
  usePoll(PREVIEW_POLL_MS, { only: ["entity", "display", "markup", "urls", "media"] });
  return (
    <article className="entity entity--preview">
      <PageHead layout={layout} fallback={{ title: `Preview: ${entity.title}`, description: "", ogTitle: entity.title, ogType: "article" }} />
      <Notice level="warning" title="Preview">
        <p>
          This is your unsaved draft of this {bundle.label.toLowerCase()}: nobody else can see it. <Link href={preview.edit_url}>Back to editing</Link>
        </p>
        {preview.presentations.length > 1 && (
          <Select
            id="preview-presentation"
            aria-label="Presentation"
            value={preview.presentation}
            options={preview.presentations.map(({ name }) => ({ value: name, label: humanize(name) }))}
            onValueChange={(presentation) => {
              router.get(window.location.pathname, { presentation }, { preserveScroll: true });
            }}
          />
        )}
      </Notice>
      <Breadcrumbs crumbs={layout?.breadcrumbs ?? []} />
      <header className="entity__header">
        <h1>{entity.title}</h1>
        <p className="teaser__meta">
          {bundle.label}
          {entity.owner !== null && <> · By {entity.owner}</>} · <Time value={entity.updated_at} />
        </p>
      </header>
      <RenderTreeView tree={display} context={{ markup, urls, media }} />
    </article>
  );
}
