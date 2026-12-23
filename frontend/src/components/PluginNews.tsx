import { Link } from "@inertiajs/react";
import { useMessages, useT } from "../hooks/useMessages";
import { browseUrl, reviewUrl } from "../lib/browse";
import { formatDateTime } from "../lib/format";
import type { PluginNews as News } from "../types/browse";
import { Notice, useClock } from "./display";

/** The line about new versions of the installed plugins: how many, which, and where each leads.
 * Nothing is fetched or installed by itself. */
export function PluginNews({ news }: { news: News | null | undefined }) {
  const t = useT();
  const { lang } = useMessages();
  const clock = useClock();
  if (news === null || news === undefined) {
    return null;
  }
  const all = [...news.updates, ...news.waiting];
  const security = all.filter((one) => one.security).length;
  const urgent = security > 0 || news.withdrawn.length > 0;
  const count = { count: all.length, security };
  const title =
    all.length === 0 ? t("browse-news-title") : t(security > 0 ? "browse-news-updates-security" : "browse-news-updates", count);
  return (
    <Notice level={urgent ? "warning" : "info"} title={title}>
      <ul className="plugin-news">
        {news.withdrawn.map((one) => (
          <li key={`withdrawn-${one.id}`}>
            <strong>{t("browse-news-withdrawn", { name: one.name, version: one.version, reason: one.reason, from: news.from })}</strong>
            {one.by_key && ` ${t("browse-withdrawn-key")}`}
          </li>
        ))}
        {news.updates.map((one) => (
          <li key={`update-${one.id}`}>
            <Link href={browseUrl(one.id)}>
              {t(one.security ? "browse-news-one-security" : "browse-news-one", {
                name: one.name,
                version: one.version,
                installed: one.installed,
              })}
            </Link>
          </li>
        ))}
        {news.waiting.map((one) => (
          <li key={`waiting-${one.id}`}>
            <Link href={reviewUrl(one.id)}>
              {one.until === null
                ? t("browse-news-waits", { name: one.name, version: one.version })
                : t("browse-news-waits-until", {
                    name: one.name,
                    version: one.version,
                    until: formatDateTime(one.until, lang, clock),
                  })}
            </Link>
          </li>
        ))}
      </ul>
    </Notice>
  );
}
