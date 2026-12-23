import { Breadcrumbs } from "../../components/Breadcrumbs";
import { PageHead } from "../../components/PageHead";
import { RenderTreeView } from "../../components/RenderTree";
import { useT } from "../../hooks/useMessages";
import { useShared } from "../../hooks/useShared";
import type { SiteCardProps } from "../../types/contract";

/** A public account card: its display name and the fields the site made public, through the card's `full` presentation. */
export default function SiteCard({ card, display, markup, urls, media, layout }: SiteCardProps) {
  const t = useT();
  const { site } = useShared();
  return (
    <article className="entity card-page">
      <PageHead layout={layout} fallback={{ title: card.title, description: t("site-card-description", { name: card.title, site: site.name }), ogTitle: card.title, ogType: "website" }} />
      <Breadcrumbs crumbs={layout?.breadcrumbs ?? []} />
      <header className="entity__header">
        {/* A name in another script gives its own direction. */}
        <h1 dir="auto">{card.title}</h1>
      </header>
      <RenderTreeView tree={display} context={{ markup, urls, media }} />
    </article>
  );
}
