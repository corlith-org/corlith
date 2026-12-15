import { Link } from "@inertiajs/react";
import { Time } from "../../components/display";
import { PageHead } from "../../components/PageHead";
import { Pagination } from "../../components/Pagination";
import { RenderTreeView } from "../../components/RenderTree";
import { useShared } from "../../hooks/useShared";
import { publicEntityUrl } from "../../lib/routes";
import type { SiteHomeProps } from "../../types/contract";

export default function Home({ items, displays, markup, media, urls, layout }: SiteHomeProps) {
  const { site } = useShared();
  const context = { markup, media, urls };
  return (
    <>
      <PageHead
        layout={layout}
        fallback={{ title: "", description: `The latest content from ${site.name}.`, ogTitle: site.name, ogType: "website" }}
      />
      <h1>{site.name}</h1>
      {items.items.length === 0 ? (
        <p className="empty-state">Nothing has been published yet.</p>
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
                    {entity.owner !== null && <>By {entity.owner} · </>}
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
