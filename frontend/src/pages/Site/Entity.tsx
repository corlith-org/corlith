import { Breadcrumbs } from "../../components/Breadcrumbs";
import { Time } from "../../components/display";
import { PageHead } from "../../components/PageHead";
import { RenderTreeView } from "../../components/RenderTree";
import { useT } from "../../hooks/useMessages";
import { useShared } from "../../hooks/useShared";
import { contentLanguageAttributes } from "../../lib/language";
import type { SiteEntityProps } from "../../types/contract";

export default function SiteEntity({ subtype, entity, display, byline = true, markup, urls, media, layout }: SiteEntityProps) {
  const t = useT();
  const { site, language } = useShared();
  // A version in another language than the page's (a fallback) says which it is.
  return (
    <article className="entity" {...contentLanguageAttributes(entity.language, language)}>
      <PageHead
        layout={layout}
        fallback={{
          title: entity.title,
          description:
            entity.owner === null
              ? t("site-entity-description", { subtype: subtype.label, site: site.name, title: entity.title })
              : t("site-entity-description-owner", { subtype: subtype.label, owner: entity.owner, site: site.name, title: entity.title }),
          ogTitle: entity.title,
          ogType: "article",
        }}
      />
      <Breadcrumbs crumbs={layout?.breadcrumbs ?? []} />
      <header className="entity__header">
        <h1>{entity.title}</h1>
        {byline && (
          <p className="teaser__meta">
            {subtype.label}
            {entity.owner !== null && <> · {entity.owner_url === undefined ? t("site-by", { owner: entity.owner }) : <a href={entity.owner_url}>{t("site-by", { owner: entity.owner })}</a>}</>} · <Time value={entity.created_at} />
          </p>
        )}
      </header>
      <RenderTreeView tree={display} context={{ markup, urls, media }} />
    </article>
  );
}
