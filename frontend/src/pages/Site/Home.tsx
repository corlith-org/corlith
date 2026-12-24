import { Link } from "@inertiajs/react";
import { Time } from "../../components/display";
import { PageHead } from "../../components/PageHead";
import { Pagination } from "../../components/Pagination";
import { RenderTreeView } from "../../components/RenderTree";
import { useT } from "../../hooks/useMessages";
import { useShared } from "../../hooks/useShared";
import { publicEntityUrl } from "../../lib/routes";
import type { SiteHomeListProps, SiteHomeProps } from "../../types/contract";
import SiteEntity from "./Entity";
import SiteListing from "./Listing";

/** `/`: the item or listing the site chose, otherwise the list of published items. */
export default function Home(props: SiteHomeProps) {
  if ("entity" in props) {
    return <SiteEntity {...props} />;
  }
  if ("listing" in props) {
    return <SiteListing {...props} home />;
  }
  return <HomeList {...props} />;
}

function HomeList({ items, displays, markup, media, urls, layout }: SiteHomeListProps) {
  const t = useT();
  const { site } = useShared();
  const context = { markup, media, urls };
  return (
    <>
      <PageHead
        layout={layout}
        fallback={{ title: "", description: t("site-home-description", { site: site.name }), ogTitle: site.name, ogType: "website" }}
      />
      <h1>{site.name}</h1>
      {items.items.length === 0 ? (
        <p className="empty-state">{t("site-home-empty")}</p>
      ) : (
        <ul className="teasers">
          {items.items.map((entity) => {
            // Own properties only (ninth review Z1, Z11).
            const display = Object.hasOwn(displays, entity.id) ? displays[entity.id] : undefined;
            const url = Object.hasOwn(urls, entity.id) ? urls[entity.id] : undefined;
            return (
              <li key={entity.id}>
                <article className="teaser" aria-labelledby={`teaser-${entity.id}`}>
                  <h2 id={`teaser-${entity.id}`}>
                    <Link href={url ?? publicEntityUrl(entity.id)}>{entity.title}</Link>
                  </h2>
                  <p className="teaser__meta">
                    {entity.owner !== null && <>{t("site-by", { owner: entity.owner })} · </>}
                    <Time value={entity.created_at} />
                  </p>
                  {display !== undefined && <RenderTreeView className="teaser__summary" tree={display} context={context} />}
                </article>
              </li>
            );
          })}
        </ul>
      )}
      <Pagination total={items.total} limit={items.limit} offset={items.offset} path="/" />
    </>
  );
}
