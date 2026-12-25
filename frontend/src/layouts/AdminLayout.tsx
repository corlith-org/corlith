import { Link, router } from "@inertiajs/react";
import { useEffect, useState, type ReactNode } from "react";
import { Button } from "../components/Button";
import { FlashMessages } from "../components/FlashMessages";
import { PageBoundary } from "../components/PageFailed";
import { StepUpDialog } from "../components/StepUpDialog";
import { useT } from "../hooks/useMessages";
import { useCan, useCurrentUrl, useShared } from "../hooks/useShared";
import { useThemeStyles } from "../hooks/useTheme";
import { useDocumentLanguage } from "../lib/language";
import { ACCOUNT_LANGUAGE_URL } from "../lib/routes";
import { useLogout } from "../lib/session";
import { pathOf } from "../lib/url";
import type { MenuItem, PluginPagesMenu } from "../types/contract";

type Entry = MenuItem | PluginPagesMenu;

function hrefs(items: readonly Entry[]): string[] {
  return items.flatMap((item) => [...(item.href === undefined ? [] : [item.href]), ...hrefs(item.children ?? [])]);
}

/** Whatever page of a plugin is open, the plugin's entry stands for it: `/plugins/<id>/`. */
function covered(href: string): string {
  const path = pathOf(href);
  return /^\/plugins\/[^/]+\//.exec(path)?.[0] ?? path;
}

/** The menu href that best matches `url`: exact, else the longest prefix ending at a `/`. */
export function activeHref(items: readonly Entry[], url: string): string | null {
  const path = pathOf(url);
  let best: string | null = null;
  for (const href of hrefs(items)) {
    const target = covered(href);
    const matches = path === target || path.startsWith(target.endsWith("/") ? target : `${target}/`);
    if (matches && (best === null || target.length > covered(best).length)) {
      best = href;
    }
  }
  return best;
}

/** Plugins' pages in sight before the rest is folded. One more is no reason to fold. */
export const PLUGINS_IN_SIGHT = 8;

function PluginPages({ group, active }: { group: PluginPagesMenu; active: string | null }) {
  const t = useT();
  const [all, setAll] = useState(false);
  const folds = group.children.length > PLUGINS_IN_SIGHT + 1;
  const shown = !folds || all ? group.children : group.children.filter((item, at) => at < PLUGINS_IN_SIGHT || item.href === active);
  return (
    <li className="menu__item menu__group">
      <h2 id="menu-plugins" className="menu__heading">
        {group.label}
      </h2>
      <ul id="menu-plugin-pages" className="menu" aria-labelledby="menu-plugins">
        {shown.map((item) => (
          <MenuEntry key={item.href} item={item} active={active} />
        ))}
      </ul>
      {folds && (
        <button
          type="button"
          className="menu__link menu__more"
          aria-expanded={all}
          aria-controls="menu-plugin-pages"
          onClick={() => {
            setAll(!all);
          }}
        >
          {all ? t("admin-shell-plugins-fewer") : t("admin-shell-plugins-more", { count: group.children.length - shown.length })}
        </button>
      )}
    </li>
  );
}

function MenuEntry({ item, active }: { item: MenuItem; active: string | null }) {
  return (
    <li className="menu__item">
      <Link href={item.href} className="menu__link" aria-current={item.href === active ? "page" : undefined}>
        {item.label}
      </Link>
      {item.children && item.children.length > 0 && <MenuList items={item.children} active={active} />}
    </li>
  );
}

function MenuList({ items, active }: { items: readonly Entry[]; active: string | null }) {
  return (
    <ul className="menu">
      {items.map((item) =>
        item.href === undefined ? (
          <PluginPages key="plugins" group={item} active={active} />
        ) : (
          <MenuEntry key={`${item.href}-${item.label}`} item={item} active={active} />
        ),
      )}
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
  // On a telephone the open menu is longer than the screen: the next page would lie below it.
  useEffect(
    () =>
      router.on("navigate", () => {
        setNavOpen(false);
      }),
    [],
  );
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
          {site.preview !== undefined && <p className="notice notice--warning">{t("admin-shell-preview", { name: site.preview })}</p>}
          <FlashMessages />
          <StepUpDialog />
          <PageBoundary>{children}</PageBoundary>
        </main>
      </div>
    </div>
  );
}
