import { Link, router } from "@inertiajs/react";
import { useRef, type ReactNode } from "react";
import { useT } from "../hooks/useMessages";
import { useLayout } from "../hooks/useLayout";
import { useShared } from "../hooks/useShared";
import { usePageStyles, useTheme, useThemeStyles } from "../hooks/useTheme";
import { useDocumentLanguage } from "../lib/language";
import { useLogout } from "../lib/session";
import { pageFrame, wantedStyles } from "../lib/theme";
import type { PageKind } from "../types/contract";
import { Button } from "./Button";
import { FlashMessages } from "./FlashMessages";
import { PageAids } from "./PageAids";
import { FocusRing } from "./FocusRing";
import { SignIn, SiteFrame } from "./SiteFrame";

function PreviewNotice({ theme }: { theme: string }) {
  const t = useT();
  return (
    <div className="preview-notice" role="status">
      <p>{t("ui-shell-previewing", { theme })}</p>
      <Button
        onClick={() => {
          router.delete("/admin/themes/preview");
        }}
      >
        {t("ui-shell-end-preview")}
      </Button>
    </div>
  );
}

/**
 * Every public page's frame — home, items, terms, previews, error and account pages — drawn by
 * Corlith's own components from the theme's choices: which zones exist, the arrangement of this
 * kind of page, the pieces placed in each zone. A theme styles it (only inside the themed root,
 * and never on account pages) but supplies no markup and no code.
 */
export function SiteShell({ kind, children }: { kind: PageKind; children: ReactNode }) {
  const t = useT();
  const signOut = useLogout();
  const { site, auth, menu, language } = useShared();
  const theme = useTheme();
  const layout = useLayout();
  // Credential pages too: `lang` and `dir` follow the page's language on client-side visits.
  useDocumentLanguage(language);
  const pageStyles = usePageStyles();
  useThemeStyles(wantedStyles(theme, kind, pageStyles));
  // Corlith's focus indicator is drawn beside the themed root, never inside it.
  const root = useRef<HTMLDivElement>(null);
  const account = auth.user ? (
    <nav aria-label={t("ui-shell-account")} className="account-nav">
      {auth.account !== undefined && <Link href={auth.account}>{t("site-account-title")}</Link>}
      {menu.length > 0 && <Link href="/admin">{t("ui-shell-administration")}</Link>}
      <Button variant="ghost" {...signOut}>
        {t("ui-shell-log-out")}
      </Button>
    </nav>
  ) : (
    site.account_links !== false && <SignIn kind={kind} />
  );
  const page = pageFrame(kind, pageStyles, layout?.to_top);
  return (
    <>
      <SiteFrame
        root={root}
        kind={kind}
        theme={theme}
        site={site.name}
        layout={layout}
        page={page}
        account={account}
        before={
          <>
            <a href="#main" className="skip-link">
              {t("ui-shell-skip")}
            </a>
            {theme.preview && theme.id !== null && <PreviewNotice theme={theme.id} />}
          </>
        }
        notices={<FlashMessages />}
      >
        {children}
      </SiteFrame>
      <PageAids {...page} />
      <FocusRing root={root} />
    </>
  );
}
