import { Link } from "@inertiajs/react";
import type { ReactNode } from "react";
import { Button } from "../components/Button";
import { FlashMessages } from "../components/FlashMessages";
import { NavTree } from "../components/NavTree";
import { useLayout } from "../hooks/useLayout";
import { useShared } from "../hooks/useShared";
import { logout } from "../lib/session";

/** Shell of the public site pages (and error pages). */
export function SiteLayout({ children }: { children: ReactNode }) {
  const { site, auth, menu } = useShared();
  const layout = useLayout();
  return (
    <div className="site">
      <a href="#main" className="skip-link">
        Skip to main content
      </a>
      <header className="topbar">
        <Link href="/" className="topbar__brand">
          {site.name}
        </Link>
        <NavTree label="Main" links={layout?.menus.main ?? []} className="topbar__nav" />
        <nav aria-label="Account" className="topbar__user">
          {auth.user ? (
            <>
              {menu.length > 0 && <Link href="/admin">Administration</Link>}
              <Button variant="ghost" onClick={logout}>
                Log out
              </Button>
            </>
          ) : (
            <Link href="/login">Log in</Link>
          )}
        </nav>
      </header>
      <main id="main" className="site__main" tabIndex={-1}>
        <FlashMessages />
        {children}
      </main>
      <footer className="site__footer">
        <NavTree label="Footer" links={layout?.menus.footer ?? []} className="site__footer-nav" />
        <p>{site.name}</p>
      </footer>
    </div>
  );
}
