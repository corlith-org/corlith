import { PageHead } from "../../components/PageHead";
import { useT } from "../../hooks/useMessages";
import { useShared } from "../../hooks/useShared";
import type { SiteAccountProps } from "../../types/contract";

/** A signed-in person's own area of the site: the pages plugins have for them. */
export default function SiteAccount({ pages, layout }: SiteAccountProps) {
  const t = useT();
  const { site } = useShared();
  const title = t("site-account-title");
  return (
    <article className="account-area">
      <PageHead layout={layout} fallback={{ title, description: t("site-account-description", { site: site.name }), ogTitle: title, ogType: "website" }} />
      <h1>{title}</h1>
      {pages.length === 0 ? (
        <p>{t("site-account-empty")}</p>
      ) : (
        <ul>
          {pages.map((page) => (
            <li key={page.href}>
              {/* A plugin's page may be a file, which only the browser can open. */}
              <a href={page.href} dir="auto">
                {page.title}
              </a>
            </li>
          ))}
        </ul>
      )}
    </article>
  );
}
