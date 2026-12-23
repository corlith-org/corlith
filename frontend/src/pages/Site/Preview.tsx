import { Link, router, usePoll } from "@inertiajs/react";
import { Breadcrumbs } from "../../components/Breadcrumbs";
import { Notice, Time } from "../../components/display";
import { PageHead } from "../../components/PageHead";
import { RenderTreeView } from "../../components/RenderTree";
import { Select } from "../../components/inputs";
import { useT } from "../../hooks/useMessages";
import { humanize } from "../../lib/format";
import type { SitePreviewProps } from "../../types/contract";

/** How often the preview reloads the working copy while it is open. */
export const PREVIEW_POLL_MS = 4000;

/**
 * An unsaved working copy as the public page shows it, for its author only: the same render
 * tree, text, media and layout as `Site/Entity`, marked as a preview, reloaded while open so it
 * follows the editor. The server answers it `no-store` and `noindex`.
 */
export default function SitePreview({ subtype, entity, display, byline = true, markup, urls, media, layout, preview }: SitePreviewProps) {
  const t = useT();
  usePoll(PREVIEW_POLL_MS, { only: ["entity", "display", "byline", "markup", "urls", "media"] });
  return (
    <article className="entity entity--preview">
      <PageHead layout={layout} fallback={{ title: t("admin-content-preview-title", { title: entity.title }), description: "", ogTitle: entity.title, ogType: "article" }} />
      <Notice level="warning" title={t("common-preview")}>
        <p>
          {t("admin-content-preview-body", { type: subtype.label.toLowerCase() })} <Link href={preview.edit_url}>{t("admin-content-preview-back")}</Link>
        </p>
        {preview.presentations.length > 1 && (
          <Select
            id="preview-presentation"
            aria-label={t("admin-content-presentation")}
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
        {byline && (
          <p className="teaser__meta">
            {subtype.label}
            {entity.owner !== null && <> · {t("admin-content-by", { owner: entity.owner })}</>} · <Time value={entity.updated_at} />
          </p>
        )}
      </header>
      <RenderTreeView tree={display} context={{ markup, urls, media }} />
    </article>
  );
}
