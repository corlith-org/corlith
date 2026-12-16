import { Link } from "@inertiajs/react";
import { useT } from "../hooks/useMessages";
import type { LanguageLink } from "../types/contract";

/**
 * The public language switcher: one link per enabled language to the same page in it. Each
 * language's name is marked with its own `lang` and direction, so it is read in that language;
 * a language without its own version of the page is still offered (the page falls back).
 */
export function LanguageSwitcher({ links }: { links: readonly LanguageLink[] }) {
  const t = useT();
  if (links.length < 2) {
    return null;
  }
  return (
    <nav aria-label={t("ui-languages")} className="language-switcher">
      <ul className="language-switcher__list">
        {links.map((link) => (
          <li key={link.code} className="language-switcher__item">
            {link.current ? (
              <span aria-current="true" lang={link.code} dir={link.dir}>
                {link.name}
              </span>
            ) : (
              <Link href={link.href} hrefLang={link.code} lang={link.code} dir={link.dir}>
                {link.name}
              </Link>
            )}
          </li>
        ))}
      </ul>
    </nav>
  );
}
