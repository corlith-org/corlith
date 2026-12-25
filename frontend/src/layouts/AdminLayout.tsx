import { Link, router } from "@inertiajs/react";
import { useEffect, useState, type ReactNode } from "react";
import { Button } from "../components/Button";
import { FlashMessages } from "../components/FlashMessages";
import { PageBoundary } from "../components/PageFailed";
import { StepUpDialog } from "../components/StepUpDialog";
import { useT } from "../hooks/useMessages";
import { useCan, useShared } from "../hooks/useShared";
import { useThemeStyles } from "../hooks/useTheme";
import { useDocumentLanguage } from "../lib/language";
import { ACCOUNT_LANGUAGE_URL } from "../lib/routes";
import { useLogout } from "../lib/session";
import { AdminMenu, OwnMenu } from "./AdminMenu";

const NO_STYLES: readonly string[] = [];

/** Shell of every `Admin/*` page: top bar, navigation from the shared `menu`, flash region. */
export function AdminLayout({ children }: { children: ReactNode }) {
  const { site, auth, menu, language } = useShared();
  const t = useT();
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
            <OwnMenu menu={menu}>
              {t("admin-shell-signed-in-as")} <strong>{auth.user.username}</strong>
            </OwnMenu>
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
          <AdminMenu menu={menu} />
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
