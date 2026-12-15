import { Link } from "@inertiajs/react";
import { useState, type ReactNode } from "react";
import { Button } from "../components/Button";
import { FlashMessages } from "../components/FlashMessages";
import { useCurrentUrl, useShared } from "../hooks/useShared";
import { logout } from "../lib/session";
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

/** Shell of every `Admin/*` page: top bar, navigation from the shared `menu`, flash region. */
export function AdminLayout({ children }: { children: ReactNode }) {
  const { site, auth, menu } = useShared();
  const url = useCurrentUrl();
  const [navOpen, setNavOpen] = useState(false);
  return (
    <div className="admin">
      <a href="#main" className="skip-link">
        Skip to main content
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
          Menu
        </Button>
        {auth.user && (
          <div className="topbar__user">
            <span>
              Signed in as <strong>{auth.user.username}</strong>
            </span>
            <Button variant="ghost" onClick={logout}>
              Log out
            </Button>
          </div>
        )}
      </header>
      <div className="admin__body">
        <nav id="admin-nav" aria-label="Administration" className={navOpen ? "sidebar sidebar--open" : "sidebar"}>
          <MenuList items={menu} active={activeHref(menu, url)} />
        </nav>
        <main id="main" className="admin__main" tabIndex={-1}>
          <FlashMessages />
          {children}
        </main>
      </div>
    </div>
  );
}
