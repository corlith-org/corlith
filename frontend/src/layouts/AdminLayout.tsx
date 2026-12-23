import { Link, router } from "@inertiajs/react";
import { useState, type ReactNode } from "react";
import { Button } from "../components/Button";
import { FlashMessages } from "../components/FlashMessages";
import { StepUpDialog } from "../components/StepUpDialog";
import { useT } from "../hooks/useMessages";
import { useCan, useCurrentUrl, useShared } from "../hooks/useShared";
import { useThemeStyles } from "../hooks/useTheme";
import { useDocumentLanguage } from "../lib/language";
import { ACCOUNT_LANGUAGE_URL } from "../lib/routes";
import { useLogout } from "../lib/session";
import { pathOf } from "../lib/url";
import type { MenuItem } from "../types/contract";

function hrefs(items: readonly MenuItem[]): string[] {
  return items.flatMap((item) => [item.href, ...hrefs(item.children ?? [])]);
}

/** The menu href that best matches `url`: exact, else the longest prefix ending at a `/`. */
export function activeHref(items: readonly MenuItem[], url: string): string | null {
  const path = pathOf(url);
  let best: string | null = null;
  for (const href of hrefs(items)) {
    const target = pathOf(href);
    const matches = path === target || path.startsWith(target.endsWith("/") ? target : `${target}/`);
    if (matches && (best === null || target.length > pathOf(best).length)) {
      best = href;
    }
  }
  return best;
}

function MenuList({ items, active }: { items: readonly MenuItem[]; active: string | null }) {
  return (
    <ul className="menu">
      {items.map((item) => (
        <li key={`${item.href}-${item.label}`} className="menu__item">
          <Link
            href={item.href}
            className="menu__link"
            aria-current={item.href === active ? "page" : undefined}
          >
            {item.label}
          </Link>
          {item.children && item.children.length > 0 && <MenuList items={item.children} active={active} />}
        </li>
      ))}
    </ul>
  );
}

const NO_STYLES: readonly string[] = [];

/** Shell of every `Admin/*` page: top bar, navigation from the shared `menu`, flash region. */
export function AdminLayout({ children }: { children: ReactNode }) {
  const { site, auth, menu, language } = useShared();
  const t = useT();
  const url = useCurrentUrl();
  const can = useCan();
  const [navOpen, setNavOpen] = useState(false);
  const signOut = useLogout();
  useDocumentLanguage(language);
  const choices = language?.enabled ?? [];
  // No theme reaches the admin: a stylesheet left by a public page visited before is removed.
  useThemeStyles(NO_STYLES);
  return (
    <div className="admin">
      <a href="#main" className="skip-link">
        {t("admin-shell-skip")}
      </a>
      <header className="topbar">
        <Link href="/" className="topbar__brand">
          {site.name}
        </Link>
        <Button
          variant="ghost"
          className="topbar__menu-toggle"
          aria-expanded={navOpen}
          aria-controls="admin-nav"
          onClick={() => {
            setNavOpen(!navOpen);
          }}
        >
          {t("admin-shell-menu")}
        </Button>
        {auth.user && (
          <div className="topbar__user">
            <span>
              {t("admin-shell-signed-in-as")} <strong>{auth.user.username}</strong>
            </span>
            {choices.length > 1 && can("languages.choose") && (
              <label className="topbar__language">
                <span className="visually-hidden">{t("admin-shell-language")}</span>
                <select
                  value={language?.code ?? ""}
                  onChange={(event) => {
                    router.put(ACCOUNT_LANGUAGE_URL, { language: event.target.value });
                  }}
                >
                  {choices.map((choice) => (
                    <option key={choice.code} value={choice.code} lang={choice.code}>
                      {choice.name}
                    </option>
                  ))}
                </select>
              </label>
            )}
            <Button variant="ghost" {...signOut}>
              {t("admin-shell-log-out")}
            </Button>
          </div>
        )}
      </header>
      <div className="admin__body">
        <nav id="admin-nav" aria-label={t("admin-shell-nav")} className={navOpen ? "sidebar sidebar--open" : "sidebar"}>
          <MenuList items={menu} active={activeHref(menu, url)} />
        </nav>
        <main id="main" className="admin__main" tabIndex={-1}>
          <FlashMessages />
          <StepUpDialog />
          {children}
        </main>
      </div>
    </div>
  );
}
