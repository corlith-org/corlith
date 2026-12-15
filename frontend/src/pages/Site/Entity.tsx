import { Breadcrumbs } from "../../components/Breadcrumbs";
import { Time } from "../../components/display";
import { PageHead } from "../../components/PageHead";
import { RenderTreeView } from "../../components/RenderTree";
import { useShared } from "../../hooks/useShared";
import { contentLanguageAttributes } from "../../lib/language";
import type { SiteEntityProps } from "../../types/contract";

export default function SiteEntity({ bundle, entity, display, markup, urls, media, layout }: SiteEntityProps) {
  const { site, language } = useShared();
  const byline = entity.owner === null ? "" : ` by ${entity.owner}`;
  // A version in another language than the page's (a fallback) says which it is.
  return (
    <article className="entity" {...contentLanguageAttributes(entity.langcode, language)}>
      <PageHead
        layout={layout}
        fallback={{
          title: entity.title,
          description: `${bundle.label}${byline} on ${site.name}: ${entity.title}`,
          ogTitle: entity.title,
          ogType: "article",
        }}
      />
      <Breadcrumbs crumbs={layout?.breadcrumbs ?? []} />
      <header className="entity__header">
        <h1>{entity.title}</h1>
        <p className="teaser__meta">
          {bundle.label}
          {entity.owner !== null && <> · By {entity.owner}</>} · <Time value={entity.created_at} />
        </p>
      </header>
      <RenderTreeView tree={display} context={{ markup, urls, media }} />
    </article>
  );
}
