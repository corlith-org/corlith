import { PageHead } from "../../components/PageHead";
import { useT } from "../../hooks/useMessages";
import { useShared } from "../../hooks/useShared";
import { OWN_SECURITY_URL } from "../../lib/routes";
import type { SiteAccountProps } from "../../types/contract";

/** A signed-in person's own area of the site: their address, their sign-in security and the pages plugins have for them. */
export default function SiteAccount({ pages, address, layout }: SiteAccountProps) {
  const t = useT();
  const { site } = useShared();
  const title = t("site-account-title");
  return (
    <article className="account-area">
      <PageHead layout={layout} fallback={{ title, description: t("site-account-description", { site: site.name }), ogTitle: title, ogType: "website" }} />
      <h1>{title}</h1>
      {address !== null && (
        <p className="account-address">
          {t("site-account-address")} <bdi>{address.email}</bdi>
          {address.confirmed ? "" : ` (${t("auth-address-unconfirmed")})`}. <a href={address.href}>{t("site-account-address-manage")}</a>
        </p>
      )}
      <p>
        <a href={OWN_SECURITY_URL}>{t("site-account-security")}</a>
      </p>
      {pages.length > 0 && (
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
