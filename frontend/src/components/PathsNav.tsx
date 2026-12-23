import { Link } from "@inertiajs/react";
import { useT } from "../hooks/useMessages";
import { messageId } from "../lib/messages";
import { PATHS_PATTERNS_URL, PATHS_PLUGINS_URL, PATHS_SETTINGS_URL, PATHS_URL, REDIRECTS_URL } from "../lib/routes";

const SECTIONS = [
  { href: PATHS_URL, label: messageId("admin-paths-nav-aliases") },
  { href: PATHS_PATTERNS_URL, label: messageId("admin-paths-nav-patterns") },
  { href: PATHS_PLUGINS_URL, label: messageId("admin-paths-nav-plugins") },
  { href: PATHS_SETTINGS_URL, label: messageId("common-settings") },
  { href: REDIRECTS_URL, label: messageId("admin-paths-nav-redirects") },
] as const;

/** Links between the address administration pages; the current one is marked. */
export function PathsNav({ current }: { current: (typeof SECTIONS)[number]["href"] }) {
  const t = useT();
  return (
    <nav aria-label={t("admin-paths-nav")} className="subnav">
      <ul className="subnav__list">
        {SECTIONS.map((section) => (
          <li key={section.href}>
            <Link href={section.href} aria-current={section.href === current ? "page" : undefined}>
              {t(section.label)}
            </Link>
          </li>
        ))}
      </ul>
    </nav>
  );
}
