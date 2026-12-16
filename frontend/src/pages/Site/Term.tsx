import { Link } from "@inertiajs/react";
import { Breadcrumbs } from "../../components/Breadcrumbs";
import { Time } from "../../components/display";
import { PageHead } from "../../components/PageHead";
import { Pagination } from "../../components/Pagination";
import { RenderTreeView } from "../../components/RenderTree";
import { useT } from "../../hooks/useMessages";
import { useShared } from "../../hooks/useShared";
import { publicEntityUrl, publicTermUrl } from "../../lib/routes";
import type { SiteTermProps, TermNode } from "../../types/contract";

function own<T>(record: Readonly<Record<string, T>>, key: string): T | undefined {
  return Object.hasOwn(record, key) ? record[key] : undefined;
}

function Children({ nodes, urls }: { nodes: TermNode[]; urls: Record<string, string> }) {
  return (
    <ul className="term-children">
      {nodes.map((node) => (
        <li key={node.id}>
          <Link href={own(urls, node.id) ?? publicTermUrl(node.id)}>{node.title}</Link>
          {node.children.length > 0 && <Children nodes={node.children} urls={urls} />}
        </li>
      ))}
    </ul>
  );
}

/** A term: its own fields, the terms below it, and the published content filed under it. */
export default function SiteTerm({ term_set, term, display, children, items, displays, markup, urls, media, layout }: SiteTermProps) {
  const t = useT();
  const { site } = useShared();
  const context = { markup, urls, media };
  return (
    <article className="term">
      <PageHead
        layout={layout}
        fallback={{ title: term.title, description: t("site-term-description", { set: term_set.label, term: term.title, site: site.name }), ogTitle: term.title, ogType: "website" }}
      />
      <Breadcrumbs crumbs={layout?.breadcrumbs ?? []} />
      <header className="entity__header">
        <h1>{term.title}</h1>
        <p className="teaser__meta">{term_set.label}</p>
      </header>
      <RenderTreeView tree={display} context={context} />
      {children.length > 0 && (
        <nav aria-label={t("site-term-below", { term: term.title })}>
          <Children nodes={children} urls={urls} />
        </nav>
      )}
      <section aria-labelledby="term-items">
        <h2 id="term-items">{t("site-term-filed", { term: term.title })}</h2>
        {items.items.length === 0 ? (
          <p className="empty-state">{t("site-term-empty")}</p>
        ) : (
          <ul className="teasers">
            {items.items.map((entity) => {
              const tree = own(displays, entity.id);
              return (
                <li key={entity.id}>
                  <article className="teaser" aria-labelledby={`teaser-${entity.id}`}>
                    <h3 id={`teaser-${entity.id}`}>
                      <Link href={own(urls, entity.id) ?? publicEntityUrl(entity.id)}>{entity.title}</Link>
                    </h3>
                    <p className="teaser__meta">
                      <Time value={entity.created_at} />
                    </p>
                    {tree !== undefined && <RenderTreeView className="teaser__summary" tree={tree} context={context} />}
                  </article>
                </li>
              );
            })}
          </ul>
        )}
        <Pagination total={items.total} limit={items.limit} offset={items.offset} path={publicTermUrl(term.id)} />
      </section>
    </article>
  );
}
