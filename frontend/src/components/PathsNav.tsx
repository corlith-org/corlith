import { Link } from "@inertiajs/react";
import { PATHS_PATTERNS_URL, PATHS_SETTINGS_URL, PATHS_URL, REDIRECTS_URL } from "../lib/routes";

const SECTIONS = [
  { href: PATHS_URL, label: "Aliases" },
  { href: PATHS_PATTERNS_URL, label: "Patterns" },
  { href: PATHS_SETTINGS_URL, label: "Settings" },
  { href: REDIRECTS_URL, label: "Redirects" },
] as const;

/** Links between the address administration pages; the current one is marked. */
export function PathsNav({ current }: { current: (typeof SECTIONS)[number]["href"] }) {
  return (
    <nav aria-label="Addresses" className="subnav">
      <ul className="subnav__list">
        {SECTIONS.map((section) => (
          <li key={section.href}>
            <Link href={section.href} aria-current={section.href === current ? "page" : undefined}>
              {section.label}
            </Link>
          </li>
        ))}
      </ul>
    </nav>
  );
}
